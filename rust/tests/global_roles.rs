//! Platform global roles and permissions. Response bodies are the shapes authrs returns
//! (src/routes/platform_global.rs and the `global` flag on tenant listings).

use authrs_client::{
    AuthrsClient, AuthrsConfig, CreatePermissionParams, Effect, ListQuery, PermissionDocument,
    PermissionStatement,
};
use serde_json::{Value, json};
use wiremock::matchers::{body_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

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

/// Mount `METHOD path` → `status` `body`, requiring the platform bearer and no `X-Tenant-ID`.
async fn platform_route(server: &MockServer, m: &str, p: &str, status: u16, body: Value) {
    Mock::given(method(m))
        .and(path(p))
        .and(header("Authorization", "Bearer ptok"))
        .and(no_tenant_header)
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .expect(1)
        .mount(server)
        .await;
}

const ROLE_ID: &str = "8d1b7c0e-3f7a-4f1e-9a3c-1c2d3e4f5a6b";
const PERM_ID: &str = "2a9f6b1c-0d4e-4c8a-b7e2-5f6a7b8c9d0e";

#[tokio::test]
async fn global_roles_crud_is_platform_scoped() {
    let (server, client) = setup().await;
    Mock::given(method("POST"))
        .and(path("/platform/global-roles"))
        .and(header("Authorization", "Bearer ptok"))
        .and(no_tenant_header)
        .and(body_json(json!({ "name": "Admin", "parentRoleId": "op" })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "id": ROLE_ID, "name": "Admin", "uid": "admin", "parentRoleId": "op", "global": true
        })))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/platform/global-roles"))
        .and(query_param("q", "uid==admin"))
        .and(no_tenant_header)
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "roles": [
            { "id": ROLE_ID, "name": "Admin", "uid": "admin", "parentRoleId": null, "global": true }
        ]})))
        .expect(1)
        .mount(&server)
        .await;
    platform_route(
        &server,
        "PUT",
        &format!("/platform/global-roles/{ROLE_ID}/parent"),
        200,
        json!({ "message": "Role parent updated." }),
    )
    .await;
    platform_route(
        &server,
        "GET",
        &format!("/platform/global-roles/{ROLE_ID}/hierarchy"),
        200,
        json!({ "ancestors": [
            { "id": "op", "name": "Operator", "uid": "operator" }
        ]}),
    )
    .await;
    platform_route(
        &server,
        "DELETE",
        &format!("/platform/global-roles/{ROLE_ID}"),
        200,
        json!({ "message": "Global role deleted" }),
    )
    .await;

    let role = client
        .create_global_role("ptok", "Admin", Some("op"))
        .await
        .unwrap();
    assert!(role.global);
    assert_eq!(role.uid.as_deref(), Some("admin"));
    let roles = client
        .list_global_roles(
            "ptok",
            &ListQuery {
                q: Some("uid==admin".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(roles[0].global && roles[0].parent_role_id.is_none());
    client
        .set_global_role_parent("ptok", ROLE_ID, None)
        .await
        .unwrap();
    let chain = client
        .get_global_role_hierarchy("ptok", ROLE_ID)
        .await
        .unwrap();
    assert_eq!(chain[0].uid, "operator");
    client.delete_global_role("ptok", ROLE_ID).await.unwrap();
}

#[tokio::test]
async fn global_permissions_and_attachments() {
    let (server, client) = setup().await;
    let doc = json!({ "version": "1.0", "statements": [{
        "sid": "admins", "effect": "allow", "principals": ["role:admin"],
        "actions": ["getUsers"], "resources": ["service:authrs/package:admin/table:users"],
        "conditions": []
    }]});
    Mock::given(method("POST"))
        .and(path("/platform/global-permissions"))
        .and(no_tenant_header)
        .respond_with(
            ResponseTemplate::new(201)
                .set_body_json(json!({ "id": PERM_ID, "name": "user admin", "global": true })),
        )
        .expect(1)
        .mount(&server)
        .await;
    platform_route(&server, "GET", "/platform/global-permissions", 200, json!({ "permissions": [
        { "id": PERM_ID, "name": "user admin", "description": null, "document": doc, "global": true }
    ]})).await;
    platform_route(&server, "GET", &format!("/platform/global-permissions/{PERM_ID}"), 200,
        json!({ "id": PERM_ID, "name": "user admin", "description": null, "document": doc, "global": true })).await;
    Mock::given(method("POST"))
        .and(path(format!(
            "/platform/global-roles/{ROLE_ID}/permissions"
        )))
        .and(no_tenant_header)
        .and(body_json(json!({ "permissionId": PERM_ID })))
        .respond_with(
            ResponseTemplate::new(201)
                .set_body_json(json!({ "message": "Permission attached to role" })),
        )
        .expect(1)
        .mount(&server)
        .await;
    platform_route(
        &server,
        "GET",
        &format!("/platform/global-roles/{ROLE_ID}/permissions"),
        200,
        json!({ "permissions": [
            { "id": PERM_ID, "name": "user admin", "document": doc, "global": true }
        ]}),
    )
    .await;
    platform_route(
        &server,
        "DELETE",
        &format!("/platform/global-roles/{ROLE_ID}/permissions/{PERM_ID}"),
        200,
        json!({ "message": "Permission detached from role" }),
    )
    .await;
    platform_route(
        &server,
        "DELETE",
        &format!("/platform/global-permissions/{PERM_ID}"),
        200,
        json!({ "message": "Global permission deleted" }),
    )
    .await;

    let created = client
        .create_global_permission(
            "ptok",
            &CreatePermissionParams {
                name: "user admin".into(),
                description: None,
                document: PermissionDocument {
                    version: "1.0".into(),
                    statements: vec![PermissionStatement {
                        sid: "admins".into(),
                        effect: Effect::Allow,
                        principals: vec!["role:admin".into()],
                        actions: vec!["getUsers".into()],
                        resources: vec!["service:authrs/package:admin/table:users".into()],
                        conditions: Some(vec![]),
                    }],
                },
                overwrite: Some(true),
            },
        )
        .await
        .unwrap();
    assert!(created.global);
    assert!(
        client
            .list_global_permissions("ptok", &ListQuery::default())
            .await
            .unwrap()[0]
            .global
    );
    assert_eq!(
        client
            .get_global_permission("ptok", PERM_ID)
            .await
            .unwrap()
            .name,
        "user admin"
    );
    client
        .attach_global_permission("ptok", ROLE_ID, PERM_ID)
        .await
        .unwrap();
    assert_eq!(
        client
            .list_global_role_permissions("ptok", ROLE_ID)
            .await
            .unwrap()
            .len(),
        1
    );
    client
        .detach_global_permission("ptok", ROLE_ID, PERM_ID)
        .await
        .unwrap();
    client
        .delete_global_permission("ptok", PERM_ID)
        .await
        .unwrap();
}

#[tokio::test]
async fn tenant_listings_carry_the_global_flag() {
    let (server, client) = setup().await;
    Mock::given(method("GET"))
        .and(path("/admin/roles"))
        .and(header("X-Tenant-ID", "acme"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "roles": [
            { "id": "a", "name": "Admin", "uid": "admin", "parentRoleId": null, "global": true },
            { "id": "p", "name": "Planner", "uid": "planner", "parentRoleId": "a", "global": false },
            // An older server: no flag at all.
            { "id": "o", "name": "Old", "uid": "old", "parentRoleId": null }
        ]})))
        .mount(&server)
        .await;
    let roles = client
        .list_roles("tok", &ListQuery::default())
        .await
        .unwrap();
    assert_eq!(
        roles.iter().map(|r| r.global).collect::<Vec<_>>(),
        [true, false, false]
    );
}
