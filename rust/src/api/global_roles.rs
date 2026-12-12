use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::seg;
use crate::types::{CreatePermissionParams, ListQuery, Permission, Role, RoleAncestor};
use crate::{AuthrsClient, Result};

/// Platform — global roles and global permissions.
///
/// Defined once on the platform and visible in every tenant, where they are read-only and
/// marked `global: true`. Tenants assign global roles to their users and groups, use them as
/// parents of their own roles, and may attach their own permissions to them. Global
/// permissions attach to global roles and apply in every tenant.
///
/// All take a **platform** session token and send no `X-Tenant-ID`. Reads need the platform
/// permission `roles:read`, changes `roles:write`.
impl AuthrsClient {
    pub async fn list_global_roles(
        &self,
        platform_token: &str,
        query: &ListQuery,
    ) -> Result<Vec<Role>> {
        #[derive(Deserialize)]
        struct Res {
            roles: Vec<Role>,
        }
        let res: Res = self
            .get("/platform/global-roles")
            .token(platform_token)
            .no_tenant()
            .list_query(query)
            .send()
            .await?;
        Ok(res.roles)
    }

    /// Create a global role. The uid (from `name`) must not be used by any global or tenant
    /// role (409); `parent_role_id` must be a global role.
    pub async fn create_global_role(
        &self,
        platform_token: &str,
        name: &str,
        parent_role_id: Option<&str>,
    ) -> Result<Role> {
        let mut body = json!({ "name": name });
        if let Some(parent) = parent_role_id {
            body["parentRoleId"] = json!(parent);
        }
        self.post("/platform/global-roles")
            .token(platform_token)
            .no_tenant()
            .json(body)
            .send()
            .await
    }

    /// Delete a global role; it disappears from every tenant's users, groups and child roles.
    pub async fn delete_global_role(&self, platform_token: &str, role_id: &str) -> Result<Value> {
        self.delete(format!("/platform/global-roles/{}", seg(role_id)))
            .token(platform_token)
            .no_tenant()
            .send()
            .await
    }

    /// Set or clear (`None`) a global role's parent, which must itself be global.
    pub async fn set_global_role_parent(
        &self,
        platform_token: &str,
        role_id: &str,
        parent_role_id: Option<&str>,
    ) -> Result<Value> {
        self.put(format!("/platform/global-roles/{}/parent", seg(role_id)))
            .token(platform_token)
            .no_tenant()
            .json(json!({ "parentRoleId": parent_role_id }))
            .send()
            .await
    }

    /// The ancestor chain (root-first) of a global role.
    pub async fn get_global_role_hierarchy(
        &self,
        platform_token: &str,
        role_id: &str,
    ) -> Result<Vec<RoleAncestor>> {
        #[derive(Deserialize)]
        struct Res {
            ancestors: Vec<RoleAncestor>,
        }
        let res: Res = self
            .get(format!("/platform/global-roles/{}/hierarchy", seg(role_id)))
            .token(platform_token)
            .no_tenant()
            .send()
            .await?;
        Ok(res.ancestors)
    }

    /// The global permissions attached to a global role (tenants' own additions are not shown).
    pub async fn list_global_role_permissions(
        &self,
        platform_token: &str,
        role_id: &str,
    ) -> Result<Vec<Permission>> {
        #[derive(Deserialize)]
        struct Res {
            permissions: Vec<Permission>,
        }
        let res: Res = self
            .get(format!(
                "/platform/global-roles/{}/permissions",
                seg(role_id)
            ))
            .token(platform_token)
            .no_tenant()
            .send()
            .await?;
        Ok(res.permissions)
    }

    pub async fn attach_global_permission(
        &self,
        platform_token: &str,
        role_id: &str,
        permission_id: &str,
    ) -> Result<Value> {
        self.post(format!(
            "/platform/global-roles/{}/permissions",
            seg(role_id)
        ))
        .token(platform_token)
        .no_tenant()
        .json(json!({ "permissionId": permission_id }))
        .send()
        .await
    }

    pub async fn detach_global_permission(
        &self,
        platform_token: &str,
        role_id: &str,
        permission_id: &str,
    ) -> Result<Value> {
        self.delete(format!(
            "/platform/global-roles/{}/permissions/{}",
            seg(role_id),
            seg(permission_id)
        ))
        .token(platform_token)
        .no_tenant()
        .send()
        .await
    }

    /// Create (or with `overwrite`, replace by name) a global permission. Principals may be
    /// `role:<global role uid or name>` or `*`; users cannot be named.
    pub async fn create_global_permission(
        &self,
        platform_token: &str,
        params: &CreatePermissionParams,
    ) -> Result<Permission> {
        self.post("/platform/global-permissions")
            .token(platform_token)
            .no_tenant()
            .json(params)
            .send()
            .await
    }

    pub async fn list_global_permissions(
        &self,
        platform_token: &str,
        query: &ListQuery,
    ) -> Result<Vec<Permission>> {
        #[derive(Deserialize)]
        struct Res {
            permissions: Vec<Permission>,
        }
        let res: Res = self
            .get("/platform/global-permissions")
            .token(platform_token)
            .no_tenant()
            .list_query(query)
            .send()
            .await?;
        Ok(res.permissions)
    }

    pub async fn get_global_permission(
        &self,
        platform_token: &str,
        permission_id: &str,
    ) -> Result<Permission> {
        self.get(format!(
            "/platform/global-permissions/{}",
            seg(permission_id)
        ))
        .token(platform_token)
        .no_tenant()
        .send()
        .await
    }

    /// Delete a global permission; it is detached from every role.
    pub async fn delete_global_permission(
        &self,
        platform_token: &str,
        permission_id: &str,
    ) -> Result<Value> {
        self.delete(format!(
            "/platform/global-permissions/{}",
            seg(permission_id)
        ))
        .token(platform_token)
        .no_tenant()
        .send()
        .await
    }
}
