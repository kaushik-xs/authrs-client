use crate::types::{PasswordPolicy, PasswordPolicyResponse};
use crate::{AuthrsClient, Result};

#[derive(serde::Deserialize)]
struct PolicyEnvelope {
    policy: PasswordPolicy,
}

/// Password policy (per tenant).
impl AuthrsClient {
    /// The current tenant's effective password policy (stored, or the server default). Public —
    /// no auth token — so signup / reset / change-password screens can show the rules up front.
    pub async fn get_password_policy(&self) -> Result<PasswordPolicy> {
        let env: PolicyEnvelope = self.get("/password-policy").send().await?;
        Ok(env.policy)
    }

    /// Admin: the tenant's password policy, and whether it is explicitly configured.
    pub async fn get_admin_password_policy(&self, token: &str) -> Result<PasswordPolicyResponse> {
        self.get("/admin/password-policy").token(token).send().await
    }

    /// Admin: replace the tenant's password policy. `None` fields take server defaults. The
    /// server answers 400 for contradictory settings (e.g. `min_length > max_length`).
    pub async fn set_password_policy(
        &self,
        token: &str,
        policy: &PasswordPolicy,
    ) -> Result<PasswordPolicyResponse> {
        self.put("/admin/password-policy")
            .token(token)
            .json(policy)
            .send()
            .await
    }

    /// Admin: remove the tenant's stored policy, reverting to the server default.
    pub async fn delete_password_policy(&self, token: &str) -> Result<PasswordPolicyResponse> {
        self.delete("/admin/password-policy")
            .token(token)
            .send()
            .await
    }
}
