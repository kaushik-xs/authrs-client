//! Platform-user endpoints. Response bodies are fixtures captured from a real authrs server
//! (tokens and secrets replaced), so these tests also pin the wire format.

use authrs_client::{
    AccessLogQuery, AuthrsClient, AuthrsConfig, CreatePlatformUserParams, Error, PlatformLoginStep,
    PlatformUserStatus, UpdatePlatformUserParams,
};
use serde_json::{Value, json};
use wiremock::matchers::{body_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

macro_rules! fixture {
    ($name:literal) => {
        serde_json::from_str::<Value>(include_str!(concat!("fixtures/platform/", $name, ".json")))
            .unwrap()
    };
}

async fn setup() -> (MockServer, AuthrsClient) {
    let server = MockServer::start().await;
    let client = AuthrsClient::new(AuthrsConfig {
        base_url: Some(server.uri()),
        tenant_id: Some("acme".into()),
        ..Default::default()
    });
    (server, client)
}

fn no_tenant_header(req: &Request) -> bool {
    !req.headers.contains_key("x-tenant-id")
}

/// Mount `METHOD path` → 200 `body`, requiring the platform bearer and no `X-Tenant-ID`.
async fn platform_route(server: &MockServer, m: &str, p: &str, body: Value) {
    Mock::given(method(m))
        .and(path(p))
        .and(header("Authorization", "Bearer ptok"))
        .and(no_tenant_header)
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .expect(1)
        .mount(server)
        .await;
}

// ── Login ────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn login_steps_parse_every_shape() {
    let (server, client) = setup().await;
    Mock::given(method("POST"))
        .and(path("/platform/login"))
        .and(no_tenant_header)
        .and(body_json(
            json!({ "email": "root@example.com", "password": "pw" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture!("login_password_change")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/platform/login/change-password"))
        .and(no_tenant_header)
        .and(body_json(json!({
            "challengeToken": "c", "newPassword": "n", "retypePassword": "n"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture!("login_mfa_enrollment")))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/platform/login/mfa/enroll"))
        .and(body_json(json!({ "challengeToken": "c" })))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture!("mfa_enrollment")))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/platform/login/mfa/confirm"))
        .and(body_json(
            json!({ "challengeToken": "c", "code": "123456" }),
        ))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture!("login_success_with_backup_codes")),
        )
        .mount(&server)
        .await;

    let step = client
        .platform_login("root@example.com", "pw")
        .await
        .unwrap();
    assert!(
        matches!(step, PlatformLoginStep::PasswordChangeRequired(_)),
        "{step:?}"
    );
    assert_eq!(step.challenge_token(), Some("tok_challengeToken"));
    assert!(step.session().is_none());

    let step = client
        .platform_change_password("c", "n", "n")
        .await
        .unwrap();
    assert!(
        matches!(step, PlatformLoginStep::MfaEnrollmentRequired(_)),
        "{step:?}"
    );

    let enrol = client.platform_begin_mfa_enrollment("c").await.unwrap();
    assert!(enrol.otpauth_url.starts_with("otpauth://"));

    let step = client
        .platform_confirm_mfa_enrollment("c", "123456")
        .await
        .unwrap();
    let session = step.session().expect("session");
    assert_eq!(session.session_token, "tok_sessionToken");
    assert!(!session.backup_codes.as_ref().unwrap().is_empty());
    assert_eq!(step.challenge_token(), None);
}

#[tokio::test]
async fn mfa_required_then_verify() {
    let (server, client) = setup().await;
    Mock::given(path("/platform/login"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture!("login_mfa_required")))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/platform/login/mfa"))
        .and(no_tenant_header)
        .and(body_json(
            json!({ "challengeToken": "tok_challengeToken", "code": "654321" }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture!("login_success")))
        .expect(1)
        .mount(&server)
        .await;

    let step = client
        .platform_login("root@example.com", "pw")
        .await
        .unwrap();
    let PlatformLoginStep::MfaRequired(m) = step else {
        panic!("{step:?}")
    };
    let done = client
        .platform_verify_mfa(&m.challenge_token, "654321")
        .await
        .unwrap();
    let s = done.session().unwrap();
    assert_eq!(
        s.backup_codes, None,
        "only the enrolment step returns backup codes"
    );
}

#[tokio::test]
async fn login_errors_surface_as_api_errors() {
    let (server, client) = setup().await;
    Mock::given(path("/platform/login"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "error": "unauthorized", "message": "Unauthorized: Invalid credentials"
        })))
        .mount(&server)
        .await;
    match client
        .platform_login("x@example.com", "bad")
        .await
        .unwrap_err()
    {
        Error::Api { status, path, .. } => {
            assert_eq!(status, 401);
            assert_eq!(path, "/platform/login");
        }
        e => panic!("{e:?}"),
    }
}

#[tokio::test]
async fn me_and_logout() {
    let (server, client) = setup().await;
    platform_route(&server, "GET", "/platform/me", fixture!("me")).await;
    platform_route(&server, "POST", "/platform/logout", fixture!("logout")).await;

    let me = client.platform_me("ptok").await.unwrap();
    assert_eq!(me.roles, ["platform_admin"]);
    assert!(me.access_all_tenants);
    assert_eq!(me.tenant_admin_scope, "write");
    assert!(
        me.platform_permissions
            .contains(&"platform_users:write".to_string())
    );
    assert_eq!(
        client.platform_logout("ptok").await.unwrap(),
        json!({ "ok": true })
    );
}

// ── Tenants ──────────────────────────────────────────────────────────────────

#[tokio::test]
async fn tenants_reach_and_manage() {
    let (server, client) = setup().await;
    platform_route(&server, "GET", "/platform/tenants", fixture!("tenants")).await;
    platform_route(&server, "GET", "/platform/tenants/acme", fixture!("tenant")).await;
    platform_route(
        &server,
        "GET",
        "/platform/tenants/acme/roles",
        fixture!("tenant_roles"),
    )
    .await;
    platform_route(
        &server,
        "GET",
        "/platform/tenants/acme/assignments",
        fixture!("tenant_assignments"),
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/platform/tenants"))
        .and(no_tenant_header)
        .and(body_json(json!({ "id": "new_co", "name": "New Co" })))
        .respond_with(ResponseTemplate::new(201).set_body_json(fixture!("tenant_created")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path("/platform/tenants/new_co"))
        .and(body_json(json!({ "status": "suspended" })))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture!("tenant_updated")))
        .expect(1)
        .mount(&server)
        .await;

    let tenants = client.platform_tenants("ptok").await.unwrap();
    assert!(tenants.iter().any(|t| t.id == "acme"));
    let acme = client.platform_tenant("ptok", "acme").await.unwrap();
    assert_eq!(acme.status, "active");
    let roles = client.platform_tenant_roles("ptok", "acme").await.unwrap();
    assert_eq!(roles[0].uid.as_deref(), Some("super_admin"));
    let assignments = client
        .platform_tenant_assignments("ptok", "acme")
        .await
        .unwrap();
    assert_eq!(assignments[0].tenant_role_uids, ["super_admin"]);
    let created = client
        .create_platform_tenant("ptok", "new_co", "New Co")
        .await
        .unwrap();
    assert_eq!(created.id, "new_co");
    let updated = client
        .update_platform_tenant("ptok", "new_co", None, Some("suspended"))
        .await
        .unwrap();
    assert_eq!(updated.status, "suspended");
}

#[tokio::test]
async fn enter_tenant_and_use_the_entered_session() {
    let (server, client) = setup().await;
    Mock::given(method("POST"))
        .and(path("/platform/tenants/acme/enter"))
        .and(header("Authorization", "Bearer ptok"))
        .and(no_tenant_header)
        .and(body_json(
            json!({ "reason": "Ticket #42", "tenantRoleUids": ["super_admin"] }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture!("entered")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/platform/tenants/globex/enter"))
        .and(body_json(json!({ "reason": "assigned" })))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture!("entered")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path("/session/validate"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(fixture!("session_validate_platform")),
        )
        .mount(&server)
        .await;
    Mock::given(path("/session/me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture!("session_me_platform")))
        .mount(&server)
        .await;

    let entered = client
        .enter_tenant(
            "ptok",
            "acme",
            "Ticket #42",
            Some(&["super_admin".to_string()]),
        )
        .await
        .unwrap();
    assert_eq!(entered.tenant_id, "acme");
    assert_eq!(entered.roles, ["super_admin"]);
    // With an assignment, no roles are sent.
    client
        .enter_tenant("ptok", "globex", "assigned", None)
        .await
        .unwrap();

    let info = client
        .validate_session(&entered.session_token)
        .await
        .unwrap();
    assert!(info.is_platform_actor());
    assert!(info.platform_user_id.is_some());
    let me = client.me(&entered.session_token).await.unwrap();
    assert_eq!(me.actor_type.as_deref(), Some("platform"));
    assert_eq!(me.entered_reason.as_deref(), Some("Ticket #42"));
    assert_eq!(me.user.email.as_deref(), Some("root@example.com"));
}

#[tokio::test]
async fn member_sessions_still_parse() {
    let (server, client) = setup().await;
    Mock::given(path("/session/validate"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture!("session_validate_member")))
        .mount(&server)
        .await;
    let info = client.validate_session("t").await.unwrap();
    assert!(!info.is_platform_actor());
    assert_eq!(info.actor_type.as_deref(), Some("user"));

    // A server that predates platform users sends neither field.
    let mut old = fixture!("session_validate_member");
    old.as_object_mut()
        .unwrap()
        .retain(|k, _| k != "actorType" && k != "platformUserId");
    server.reset().await;
    Mock::given(path("/session/validate"))
        .respond_with(ResponseTemplate::new(200).set_body_json(old))
        .mount(&server)
        .await;
    let info = client.validate_session("t").await.unwrap();
    assert_eq!(info.actor_type, None);
    assert!(!info.is_platform_actor());
}

// ── Platform users, roles, assignments ───────────────────────────────────────

#[tokio::test]
async fn platform_user_management() {
    let (server, client) = setup().await;
    let uid = fixture!("user")["id"].as_str().unwrap().to_string();
    Mock::given(method("POST"))
        .and(path("/platform/users"))
        .and(no_tenant_header)
        .and(body_json(json!({
            "email": "ops@example.com", "firstName": "Ops", "temporaryPassword": "pw",
            "roles": ["platform_support"], "accessAllTenants": false
        })))
        .respond_with(ResponseTemplate::new(201).set_body_json(fixture!("user")))
        .expect(1)
        .mount(&server)
        .await;
    platform_route(&server, "GET", "/platform/users", fixture!("users")).await;
    platform_route(
        &server,
        "GET",
        &format!("/platform/users/{uid}"),
        fixture!("user"),
    )
    .await;
    platform_route(
        &server,
        "PUT",
        &format!("/platform/users/{uid}/roles/platform_viewer"),
        fixture!("user_after_grant"),
    )
    .await;
    platform_route(
        &server,
        "DELETE",
        &format!("/platform/users/{uid}/roles/platform_viewer"),
        fixture!("user"),
    )
    .await;
    Mock::given(method("PATCH"))
        .and(path(format!("/platform/users/{uid}")))
        .and(body_json(json!({ "status": "suspended" })))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture!("user_suspended")))
        .expect(1)
        .mount(&server)
        .await;
    platform_route(&server, "GET", "/platform/roles", fixture!("roles")).await;

    let user = client
        .create_platform_user(
            "ptok",
            &CreatePlatformUserParams {
                email: "ops@example.com".into(),
                first_name: Some("Ops".into()),
                temporary_password: "pw".into(),
                roles: vec!["platform_support".into()],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(user.email.as_deref(), Some("ops@example.com"));
    assert!(!user.mfa_enabled);
    assert_eq!(client.list_platform_users("ptok").await.unwrap().len(), 2);
    client.get_platform_user("ptok", &uid).await.unwrap();
    let granted = client
        .grant_platform_role("ptok", &uid, "platform_viewer")
        .await
        .unwrap();
    assert_eq!(granted.roles, ["platform_support", "platform_viewer"]);
    let revoked = client
        .revoke_platform_role("ptok", &uid, "platform_viewer")
        .await
        .unwrap();
    assert_eq!(revoked.roles, ["platform_support"]);
    let suspended = client
        .update_platform_user(
            "ptok",
            &uid,
            &UpdatePlatformUserParams {
                status: Some(PlatformUserStatus::Suspended),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(suspended.status, "suspended");
    let roles = client.list_platform_roles("ptok").await.unwrap();
    let admin = roles.iter().find(|r| r.uid == "platform_admin").unwrap();
    assert_eq!(admin.tenant_admin_scope, "write");
}

#[tokio::test]
async fn assignments() {
    let (server, client) = setup().await;
    let uid = fixture!("user")["id"].as_str().unwrap().to_string();
    Mock::given(method("PUT"))
        .and(path(format!("/platform/users/{uid}/tenants/acme")))
        .and(header("Authorization", "Bearer ptok"))
        .and(no_tenant_header)
        .and(body_json(json!({
            "tenantRoleUids": ["super_admin"], "expiresAt": "2030-01-01T00:00:00Z"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture!("assignment")))
        .expect(1)
        .mount(&server)
        .await;
    platform_route(
        &server,
        "GET",
        &format!("/platform/users/{uid}/tenants"),
        fixture!("user_assignments"),
    )
    .await;
    platform_route(
        &server,
        "DELETE",
        &format!("/platform/users/{uid}/tenants/acme"),
        fixture!("unassigned"),
    )
    .await;

    let a = client
        .assign_tenant(
            "ptok",
            &uid,
            "acme",
            &["super_admin".to_string()],
            Some("2030-01-01T00:00:00Z"),
        )
        .await
        .unwrap();
    assert_eq!(a.tenant_id, "acme");
    assert!(a.expires_at.unwrap().starts_with("2030-01-01"));
    assert_eq!(
        client
            .platform_user_assignments("ptok", &uid)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        client.unassign_tenant("ptok", &uid, "acme").await.unwrap(),
        json!({ "ok": true })
    );
}

#[tokio::test]
async fn assign_without_expiry_sends_null() {
    let (server, client) = setup().await;
    Mock::given(method("PUT"))
        .and(path("/platform/users/u1/tenants/acme"))
        .and(body_json(
            json!({ "tenantRoleUids": ["viewer"], "expiresAt": null }),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture!("assignment")))
        .expect(1)
        .mount(&server)
        .await;
    client
        .assign_tenant("ptok", "u1", "acme", &["viewer".to_string()], None)
        .await
        .unwrap();
}

// ── Audit ────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn audit_platform_and_tenant_side() {
    let (server, client) = setup().await;
    Mock::given(method("GET"))
        .and(path("/platform/audit"))
        .and(no_tenant_header)
        .and(query_param("tenantId", "acme"))
        .and(query_param("event", "enter"))
        .and(query_param("limit", "5"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture!("audit")))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/admin/platform-access"))
        .and(header("X-Tenant-ID", "acme"))
        .and(header("Authorization", "Bearer t"))
        .and(query_param("event", "enter"))
        .respond_with(ResponseTemplate::new(200).set_body_json(fixture!("platform_access")))
        .expect(1)
        .mount(&server)
        .await;

    let q = AccessLogQuery {
        tenant_id: Some("acme".into()),
        event: Some("enter".into()),
        limit: Some(5),
        ..Default::default()
    };
    let entries = client.platform_audit("ptok", &q).await.unwrap();
    assert!(!entries.is_empty());
    let access = client.platform_access("t", &q).await.unwrap();
    let e = &access[0];
    assert_eq!(e.event, "enter");
    assert_eq!(e.reason.as_deref(), Some("Ticket #42"));
    assert_eq!(e.email.as_deref(), Some("root@example.com"));
    assert!(e.detail.as_ref().unwrap()["tenantRoleUids"].is_array());
}
