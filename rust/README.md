# authrs-client (Rust)

Typed async Rust client for the [Authrs](https://github.com/kaushik-xs/authrs-client) multi-tenant authentication service.

It mirrors the TypeScript client [`@kaushik91/authrs-client`](https://www.npmjs.com/package/@kaushik91/authrs-client) method-for-method, and both are released together under the same version number.

## Installation

```sh
cargo add authrs-client
```

TLS defaults to `rustls`. To use the platform TLS stack instead:

```toml
authrs-client = { version = "*", default-features = false, features = ["native-tls"] }
```

## Quick Start

```rust
use authrs_client::{AuthrsClient, AuthrsConfig, LoginResult};

#[tokio::main]
async fn main() -> authrs_client::Result<()> {
    let client = AuthrsClient::new(AuthrsConfig {
        base_url: Some("https://auth.example.com".into()),
        tenant_id: Some("acme".into()),
        ..Default::default()
    });

    let token = match client.login_email_password("jane@acme.com", "s3cret").await? {
        LoginResult::Success(s) => s.session_token,
        LoginResult::MfaRequired(m) => client.validate_mfa(&m.mfa_token, "123456").await?.session_token,
        LoginResult::PasswordChangeRequired(p) => {
            match client.force_change_password(&p.change_token, "n3w", "n3w").await? {
                LoginResult::Success(s) => s.session_token,
                other => panic!("unexpected: {other:?}"),
            }
        }
    };

    let me = client.me(&token).await?;
    println!("{} has roles {:?}", me.user_id, me.roles);
    Ok(())
}
```

## Configuration

| Field         | Env var            | Default                 |
| ------------- | ------------------ | ----------------------- |
| `base_url`    | `AUTHRS_BASE_URL`  | `http://localhost:3000` |
| `tenant_id`   | `AUTHRS_TENANT_ID` | `""` (no `X-Tenant-ID`) |
| `http_client` | —                  | `reqwest::Client::default()` |

`AuthrsClient::from_env()` builds a client purely from the environment. The client is cheap to `clone()` — clones share one connection pool, so keep one per process instead of the TS `getAuthrsClient()` singleton.

## Error Handling

Every method returns `authrs_client::Result<T>`. Non-2xx responses become `Error::Api { method, path, status, body }`:

```rust
use authrs_client::Error;

match client.list_tenants(&token).await {
    Err(Error::Api { status: 403, body, .. }) => eprintln!("not a builder: {body}"),
    Err(e) => return Err(e),
    Ok(tenants) => println!("{} tenants", tenants.len()),
}
```

`err.status()` and `err.body()` are also available as accessors.

When a new password fails the tenant's password policy, `err.password_violations()` lists every
failed rule (`code` + `message`); it is empty for any other error:

```rust
if let Err(e) = client.reset_password(&token, &pw, &pw).await {
    for v in e.password_violations() {
        eprintln!("{}: {}", v.code, v.message); // e.g. "password_too_short: …"
    }
}
```

## Password policy

```rust
use authrs_client::PasswordPolicy;

// Public: show the rules on signup / reset screens.
let policy = client.get_password_policy().await?;

// Admin: `None` fields take the server defaults.
client
    .set_password_policy(&admin_token, &PasswordPolicy {
        min_length: Some(12),
        require_uppercase: Some(true),
        require_digit: Some(true),
        ..Default::default()
    })
    .await?;
let current = client.get_admin_password_policy(&admin_token).await?; // { policy, configured }
client.delete_password_policy(&admin_token).await?; // back to the server default
```

## Platform users

Platform users are operators above tenants: they log in once (MFA is mandatory), see only
the tenants assigned to them (or all tenants with `access_all_tenants`), and **enter** a
tenant with a reason to get a tenant session. Platform calls send no `X-Tenant-ID`.

```rust
use authrs_client::{AccessLogQuery, PlatformLoginStep};

// 1. Log in. The first login may require a password change, then MFA enrolment.
let mut step = client.platform_login("ops@example.com", &password).await?;
if let PlatformLoginStep::PasswordChangeRequired(c) = &step {
    step = client.platform_change_password(&c.challenge_token, &new_pw, &new_pw).await?;
}
let platform = match step {
    PlatformLoginStep::MfaEnrollmentRequired(c) => {
        let enrol = client.platform_begin_mfa_enrollment(&c.challenge_token).await?; // show enrol.otpauth_url as a QR code
        client.platform_confirm_mfa_enrollment(&c.challenge_token, &code).await? // includes backup_codes, shown once
    }
    PlatformLoginStep::MfaRequired(c) => client.platform_verify_mfa(&c.challenge_token, &code).await?,
    other => other,
};
let platform_token = platform.session().expect("logged in").session_token.clone();

// 2. Reach and enter a tenant. The entered session works on tenant routes, never on /platform/*.
let tenants = client.platform_tenants(&platform_token).await?;
let entered = client.enter_tenant(&platform_token, "acme", "Ticket #42", None).await?;
let info = client.validate_session(&entered.session_token).await?;
assert!(info.is_platform_actor());

// 3. Manage (needs the right platform permissions).
client.assign_tenant(&platform_token, &user_id, "acme", &["super_admin".into()], None).await?;
let audit = client.platform_audit(&platform_token, &AccessLogQuery::default()).await?;
```

- `enter_tenant`'s `tenant_role_uids` is `None` when you have an assignment to the tenant;
  pass the tenant's own role uids only when you reach it through access to all tenants.
- `platform_logout` ends **all** of the user's platform-issued sessions, on every device.
- Tenant side: `platform_access(token, &query)` lists which platform users entered the
  client's tenant, when and why.
- `SessionInfo` / `Me` now carry `actor_type` (`"user"` | `"platform"`) and
  `platform_user_id`; both are `None` from servers that predate platform users.
- `list_tenants` is the legacy builder route; platform users use `platform_tenants`.

These methods are Rust-only: the TypeScript client has not been updated.

## Mapping from the TypeScript client

- Method names are snake_case: `loginEmailPassword` → `login_email_password`, `loginWhatsAppOtpRequest` → `login_whatsapp_otp_request`.
- Types drop the `Authrs` prefix: `AuthrsUser` → `User`, `AuthrsLoginResult` → `LoginResult` (an enum — `match` on it instead of `isLoginSuccess`/`isMfaRequired`/`isPasswordChangeRequired`, or use the `is_*` helpers).
- Optional trailing arguments become `Option<_>` (`create_role(token, name, None)`); options objects become structs with `Default` (`ListQuery`, `SignupOptions`, `CreateUserParams`, …).
- `listUsers(token, { includeArchived, ...query })` → `list_users(token, &query, include_archived)`.
- Single-field list wrappers are unwrapped: `listRoles` returns `{ roles }` in TS and `Vec<Role>` here; availability checks return `bool`.
- `UpdateGroupParams.description` is `Option<Option<String>>`: `None` leaves it unchanged, `Some(None)` clears it.
- Endpoints the TS client types as `unknown` return `serde_json::Value`.

See the [TypeScript README](../typescript/README.md) for per-endpoint behaviour (tenant scoping, SSO, MFA, RSQL filters, permission documents) — it applies unchanged.
