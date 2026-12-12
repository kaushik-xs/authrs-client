use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::{Request, seg};
use crate::types::{
    AccessLogQuery, CreatePlatformUserParams, EnteredSession, MfaEnrollment, PlatformAccessEntry,
    PlatformLoginStep, PlatformMe, PlatformRole, PlatformUser, ReachableTenant, Role, Tenant,
    TenantAssignment, UpdatePlatformUserParams,
};
use crate::{AuthrsClient, Result};

/// Builder platform (legacy): the builder tenant's `ALLOWED_ROLES` holders.
impl AuthrsClient {
    /// List every tenant on the server. Restricted to a session in the builder tenant holding an
    /// allowed builder role — other callers get a 403 ([`Error::Api`](crate::Error::Api)). Uses
    /// the session token and the client's configured tenant (which must be the builder tenant).
    ///
    /// Platform users use [`platform_tenants`](Self::platform_tenants) instead.
    pub async fn list_tenants(&self, token: &str) -> Result<Vec<Tenant>> {
        #[derive(Deserialize)]
        struct Res {
            tenants: Vec<Tenant>,
        }
        let res: Res = self.get("/tenants").token(token).send().await?;
        Ok(res.tenants)
    }
}

/// Platform login (no `X-Tenant-ID`). MFA is mandatory: a login always ends with
/// `platform_verify_mfa`, or with `platform_confirm_mfa_enrollment` the first time.
///
/// ```no_run
/// use authrs_client::{AuthrsClient, PlatformLoginStep};
///
/// # async fn run(client: AuthrsClient, code: &str) -> authrs_client::Result<()> {
/// let step = client.platform_login("ops@example.com", "pw").await?;
/// if let PlatformLoginStep::MfaRequired(m) = step {
///     let done = client.platform_verify_mfa(&m.challenge_token, code).await?;
///     println!("platform session: {:?}", done.session().map(|s| &s.session_token));
/// }
/// # Ok(())
/// # }
/// ```
impl AuthrsClient {
    /// Step 1: email + password. A correct password on an account that isn't an active
    /// platform user gets the same 401 as a wrong one.
    pub async fn platform_login(&self, email: &str, password: &str) -> Result<PlatformLoginStep> {
        self.post("/platform/login")
            .no_tenant()
            .json(json!({ "email": email, "password": password }))
            .send()
            .await
    }

    /// Forced password change (default password policy). Returns the next step.
    pub async fn platform_change_password(
        &self,
        challenge_token: &str,
        new_password: &str,
        retype_password: &str,
    ) -> Result<PlatformLoginStep> {
        self.post("/platform/login/change-password")
            .no_tenant()
            .json(json!({
                "challengeToken": challenge_token,
                "newPassword": new_password,
                "retypePassword": retype_password,
            }))
            .send()
            .await
    }

    /// First login: start authenticator enrolment (render `otpauth_url` as a QR code).
    pub async fn platform_begin_mfa_enrollment(
        &self,
        challenge_token: &str,
    ) -> Result<MfaEnrollment> {
        self.post("/platform/login/mfa/enroll")
            .no_tenant()
            .json(json!({ "challengeToken": challenge_token }))
            .send()
            .await
    }

    /// First login: confirm enrolment with a code. Returns the session with backup codes.
    pub async fn platform_confirm_mfa_enrollment(
        &self,
        challenge_token: &str,
        code: &str,
    ) -> Result<PlatformLoginStep> {
        self.post("/platform/login/mfa/confirm")
            .no_tenant()
            .json(json!({ "challengeToken": challenge_token, "code": code }))
            .send()
            .await
    }

    /// Verify a TOTP or backup code. Wrong codes also count towards account lockout.
    pub async fn platform_verify_mfa(
        &self,
        challenge_token: &str,
        code: &str,
    ) -> Result<PlatformLoginStep> {
        self.post("/platform/login/mfa")
            .no_tenant()
            .json(json!({ "challengeToken": challenge_token, "code": code }))
            .send()
            .await
    }

    /// End the platform session — and ALL of this user's platform-issued sessions, including
    /// tenant sessions entered from any device.
    pub async fn platform_logout(&self, platform_token: &str) -> Result<Value> {
        self.post("/platform/logout")
            .token(platform_token)
            .no_tenant()
            .send()
            .await
    }

    /// The current platform user, its roles and permissions.
    pub async fn platform_me(&self, platform_token: &str) -> Result<PlatformMe> {
        self.get("/platform/me")
            .token(platform_token)
            .no_tenant()
            .send()
            .await
    }
}

/// Platform tenants: reach and enter (no `X-Tenant-ID`; the tenant is in the path).
impl AuthrsClient {
    /// Tenants this platform user can reach (assigned, or all with access to all tenants),
    /// including suspended ones. Requires `tenants:read`.
    pub async fn platform_tenants(&self, platform_token: &str) -> Result<Vec<ReachableTenant>> {
        #[derive(Deserialize)]
        struct Res {
            tenants: Vec<ReachableTenant>,
        }
        let res: Res = self
            .get("/platform/tenants")
            .token(platform_token)
            .no_tenant()
            .send()
            .await?;
        Ok(res.tenants)
    }

    /// One reachable tenant. 404 when it doesn't exist or isn't reachable.
    pub async fn platform_tenant(
        &self,
        platform_token: &str,
        tenant_id: &str,
    ) -> Result<ReachableTenant> {
        self.get(format!("/platform/tenants/{}", seg(tenant_id)))
            .token(platform_token)
            .no_tenant()
            .send()
            .await
    }

    /// Enter a tenant with a reason (required and audited on every entry). Returns a tenant
    /// session that works on tenant routes but never on `/platform/*`.
    ///
    /// `tenant_role_uids` must be `None` when you have an assignment to the tenant (its roles
    /// are used), and is required when you reach it only through access to all tenants.
    pub async fn enter_tenant(
        &self,
        platform_token: &str,
        tenant_id: &str,
        reason: &str,
        tenant_role_uids: Option<&[String]>,
    ) -> Result<EnteredSession> {
        let mut body = json!({ "reason": reason });
        if let Some(r) = tenant_role_uids {
            body["tenantRoleUids"] = json!(r);
        }
        self.post(format!("/platform/tenants/{}/enter", seg(tenant_id)))
            .token(platform_token)
            .no_tenant()
            .json(body)
            .send()
            .await
    }

    /// The roles usable in a tenant — its own and the global ones (`Role::global`) — for
    /// choosing an assignment's `tenant_role_uids`.
    pub async fn platform_tenant_roles(
        &self,
        platform_token: &str,
        tenant_id: &str,
    ) -> Result<Vec<Role>> {
        #[derive(Deserialize)]
        struct Res {
            roles: Vec<Role>,
        }
        let res: Res = self
            .get(format!("/platform/tenants/{}/roles", seg(tenant_id)))
            .token(platform_token)
            .no_tenant()
            .send()
            .await?;
        Ok(res.roles)
    }

    /// Platform users assigned to a tenant (current and expired). Requires `platform_users:read`.
    pub async fn platform_tenant_assignments(
        &self,
        platform_token: &str,
        tenant_id: &str,
    ) -> Result<Vec<TenantAssignment>> {
        #[derive(Deserialize)]
        struct Res {
            assignments: Vec<TenantAssignment>,
        }
        let res: Res = self
            .get(format!("/platform/tenants/{}/assignments", seg(tenant_id)))
            .token(platform_token)
            .no_tenant()
            .send()
            .await?;
        Ok(res.assignments)
    }

    /// Create a tenant (`id` lower snake_case). Requires `tenants:create` and access to all tenants.
    pub async fn create_platform_tenant(
        &self,
        platform_token: &str,
        id: &str,
        name: &str,
    ) -> Result<Tenant> {
        self.post("/platform/tenants")
            .token(platform_token)
            .no_tenant()
            .json(json!({ "id": id, "name": name }))
            .send()
            .await
    }

    /// Rename and/or suspend / reactivate (`status`: `active` | `suspended`) a reachable tenant.
    /// Suspending ends platform users' entered sessions in it.
    pub async fn update_platform_tenant(
        &self,
        platform_token: &str,
        tenant_id: &str,
        name: Option<&str>,
        status: Option<&str>,
    ) -> Result<Tenant> {
        let mut body = json!({});
        if let Some(n) = name {
            body["name"] = json!(n);
        }
        if let Some(s) = status {
            body["status"] = json!(s);
        }
        self.patch(format!("/platform/tenants/{}", seg(tenant_id)))
            .token(platform_token)
            .no_tenant()
            .json(body)
            .send()
            .await
    }
}

/// Platform user management (no `X-Tenant-ID`).
impl AuthrsClient {
    /// Requires `platform_users:read`.
    pub async fn list_platform_users(&self, platform_token: &str) -> Result<Vec<PlatformUser>> {
        #[derive(Deserialize)]
        struct Res {
            users: Vec<PlatformUser>,
        }
        let res: Res = self
            .get("/platform/users")
            .token(platform_token)
            .no_tenant()
            .send()
            .await?;
        Ok(res.users)
    }

    pub async fn get_platform_user(
        &self,
        platform_token: &str,
        user_id: &str,
    ) -> Result<PlatformUser> {
        self.get(format!("/platform/users/{}", seg(user_id)))
            .token(platform_token)
            .no_tenant()
            .send()
            .await
    }

    /// Create a platform user (always a new account). Requires `platform_users:write`.
    pub async fn create_platform_user(
        &self,
        platform_token: &str,
        params: &CreatePlatformUserParams,
    ) -> Result<PlatformUser> {
        self.post("/platform/users")
            .token(platform_token)
            .no_tenant()
            .json(params)
            .send()
            .await
    }

    /// Suspend / reactivate and/or change access to all tenants (all-or-nothing).
    pub async fn update_platform_user(
        &self,
        platform_token: &str,
        user_id: &str,
        params: &UpdatePlatformUserParams,
    ) -> Result<PlatformUser> {
        self.patch(format!("/platform/users/{}", seg(user_id)))
            .token(platform_token)
            .no_tenant()
            .json(params)
            .send()
            .await
    }

    /// Grant a platform role (by uid) whose rights are within your own.
    pub async fn grant_platform_role(
        &self,
        platform_token: &str,
        user_id: &str,
        role_uid: &str,
    ) -> Result<PlatformUser> {
        self.put(format!(
            "/platform/users/{}/roles/{}",
            seg(user_id),
            seg(role_uid)
        ))
        .token(platform_token)
        .no_tenant()
        .send()
        .await
    }

    /// Remove a platform role. Ends all of the user's sessions.
    pub async fn revoke_platform_role(
        &self,
        platform_token: &str,
        user_id: &str,
        role_uid: &str,
    ) -> Result<PlatformUser> {
        self.delete(format!(
            "/platform/users/{}/roles/{}",
            seg(user_id),
            seg(role_uid)
        ))
        .token(platform_token)
        .no_tenant()
        .send()
        .await
    }

    /// A platform user's current assignments (only tenants you can reach).
    pub async fn platform_user_assignments(
        &self,
        platform_token: &str,
        user_id: &str,
    ) -> Result<Vec<TenantAssignment>> {
        #[derive(Deserialize)]
        struct Res {
            assignments: Vec<TenantAssignment>,
        }
        let res: Res = self
            .get(format!("/platform/users/{}/tenants", seg(user_id)))
            .token(platform_token)
            .no_tenant()
            .send()
            .await?;
        Ok(res.assignments)
    }

    /// Assign (or re-assign) a platform user to a tenant with that tenant's OWN role uids and
    /// an optional expiry (RFC 3339). Replacing an assignment ends the user's sessions there.
    /// You can't change your own assignments.
    pub async fn assign_tenant(
        &self,
        platform_token: &str,
        user_id: &str,
        tenant_id: &str,
        tenant_role_uids: &[String],
        expires_at: Option<&str>,
    ) -> Result<TenantAssignment> {
        self.put(format!(
            "/platform/users/{}/tenants/{}",
            seg(user_id),
            seg(tenant_id)
        ))
        .token(platform_token)
        .no_tenant()
        .json(json!({ "tenantRoleUids": tenant_role_uids, "expiresAt": expires_at }))
        .send()
        .await
    }

    /// Remove an assignment; ends the user's sessions in that tenant.
    pub async fn unassign_tenant(
        &self,
        platform_token: &str,
        user_id: &str,
        tenant_id: &str,
    ) -> Result<Value> {
        self.delete(format!(
            "/platform/users/{}/tenants/{}",
            seg(user_id),
            seg(tenant_id)
        ))
        .token(platform_token)
        .no_tenant()
        .send()
        .await
    }

    /// Requires `platform_users:read`.
    pub async fn list_platform_roles(&self, platform_token: &str) -> Result<Vec<PlatformRole>> {
        #[derive(Deserialize)]
        struct Res {
            roles: Vec<PlatformRole>,
        }
        let res: Res = self
            .get("/platform/roles")
            .token(platform_token)
            .no_tenant()
            .send()
            .await?;
        Ok(res.roles)
    }

    /// The platform access log. Requires `audit:read`; without access to all tenants you see
    /// rows for reachable tenants plus your own.
    pub async fn platform_audit(
        &self,
        platform_token: &str,
        query: &AccessLogQuery,
    ) -> Result<Vec<PlatformAccessEntry>> {
        #[derive(Deserialize)]
        struct Res {
            entries: Vec<PlatformAccessEntry>,
        }
        let mut req = self
            .get("/platform/audit")
            .token(platform_token)
            .no_tenant();
        if let Some(v) = &query.tenant_id {
            req = req.query("tenantId", v);
        }
        let res: Res = access_query(req, query).send().await?;
        Ok(res.entries)
    }

    /// Tenant side: which platform users entered THIS client's tenant, when and why, and what
    /// they changed. Sends `X-Tenant-ID`; `query.tenant_id` is ignored.
    pub async fn platform_access(
        &self,
        token: &str,
        query: &AccessLogQuery,
    ) -> Result<Vec<PlatformAccessEntry>> {
        #[derive(Deserialize)]
        struct Res {
            entries: Vec<PlatformAccessEntry>,
        }
        let req = self.get("/admin/platform-access").token(token);
        let res: Res = access_query(req, query).send().await?;
        Ok(res.entries)
    }
}

/// The audit filters shared by `platform_audit` and `platform_access`.
fn access_query<'a>(mut req: Request<'a>, q: &AccessLogQuery) -> Request<'a> {
    if let Some(v) = &q.platform_user_id {
        req = req.query("platformUserId", v);
    }
    if let Some(v) = &q.event {
        req = req.query("event", v);
    }
    if let Some(v) = q.limit {
        req = req.query("limit", v);
    }
    if let Some(v) = q.offset {
        req = req.query("offset", v);
    }
    req
}
