# authrs-client usage guide

Per-endpoint behaviour of the Authrs API as seen through the Rust client. Installation, quick
start, configuration, error handling and the password-policy summary are in the
[README](../README.md); this guide assumes you have read it.

Every method is an `async fn` on [`AuthrsClient`] returning `authrs_client::Result<T>`. The
examples run inside an async function that itself returns `authrs_client::Result<_>`, so they
use `?`. Types are referred to by name (`User`, `LoginResult`, `ListQuery`, …); their fields
are documented on docs.rs.

```rust
use authrs_client::{AuthrsClient, AuthrsConfig};

let client = AuthrsClient::new(AuthrsConfig {
    base_url: Some("https://auth.example.com".into()),
    tenant_id: Some("acme".into()),
    ..Default::default()
});
```

Build one client per process and `clone()` it where needed; clones share the connection pool.

## Contents

- [Conventions](#conventions)
- [Health](#health)
- [Authentication](#authentication)
- [Single sign-on across tenants](#single-sign-on-across-tenants)
- [Availability checks](#availability-checks)
- [Session](#session)
- [MFA](#mfa)
- [Listing with RSQL](#listing-with-rsql)
- [Admin — Users](#admin--users)
- [Admin — Roles](#admin--roles)
- [Admin — Groups](#admin--groups)
- [Admin — Permissions](#admin--permissions)
- [Admin — Packages](#admin--packages)
- [Admin — Password policy](#admin--password-policy)
- [Admin — KV store](#admin--kv-store)
- [Platform](#platform)
- [Common patterns](#common-patterns)

## Conventions

**Tenant header.** The client sends `X-Tenant-ID: <tenant_id>` on tenant-scoped calls (when
`tenant_id` is non-empty). Identity-scoped and token-scoped calls never send it, whatever the
client is configured with. Each section below says which applies.

**Tokens.** A `token: &str` argument is sent as `Authorization: Bearer <token>`. Depending on
the method it is a session token, an admin session token, an identity token (SSO), or one of
the short-lived challenge tokens (`mfa_token`, `change_token`) that are sent in the body instead.

**Login results.** Every login-style method (`login_email_password`, `login_username_password`,
`login_otp_verify`, `oauth_callback`, `select_tenant`, `switch_tenant`, `force_change_password`)
returns a [`LoginResult`]:

```rust
use authrs_client::LoginResult;

match client.login_email_password("jane@example.com", "s3cr3t!").await? {
    LoginResult::Success(s) => println!("{} until {}", s.session_token, s.expires_at),
    LoginResult::MfaRequired(m) => { /* client.validate_mfa(&m.mfa_token, code) */ }
    LoginResult::PasswordChangeRequired(p) => { /* client.force_change_password(&p.change_token, ..) */ }
}
```

`is_success()`, `is_mfa_required()`, `is_password_change_required()` and `session_token()`
are available when a full `match` is more than you need.

**Errors.** Non-2xx responses are `Error::Api { method, path, status, body }`. The Authrs
server's error body is `{ "error": "<code>", "message": "…" }`, plus `violations` for a
password-policy failure (read with `err.password_violations()`):

```rust
use authrs_client::Error;

match client.login_email_password(email, password).await {
    Err(Error::Api { status: 403, body, .. }) if body["error"] == "access_expired" => {
        eprintln!("account access has expired");
    }
    Err(e) => return Err(e),
    Ok(result) => { /* … */ }
}
```

**Empty responses.** Methods whose response the server does not describe return
`serde_json::Value` (often `{}` or a `{ "message": … }` object). Treat `Ok(_)` as success.

## Health

No tenant header, no token.

| Method | Returns |
|---|---|
| `health_check()` | `HealthStatus` — `{ status: "ok" }` |
| `get_metrics()` | `Value` — the Prometheus text body arrives as a JSON string |
| `get_spec()` | `Value` — the OpenAPI document |

```rust
let health = client.health_check().await?;
assert_eq!(health.status, "ok");

let metrics = client.get_metrics().await?;
let text = metrics.as_str().unwrap_or_default();
```

## Authentication

These methods are tenant-scoped (they send `X-Tenant-ID`) and take no token, except where
noted. For logging in once across tenants, see [Single sign-on](#single-sign-on-across-tenants).

### Sign up — `signup`

`signup(first_name, last_name, email, password, retype_password, opts: SignupOptions)`
registers a user in the client's tenant. The email (and mobile, if given) is a **global
identity handle**: if it already belongs to an identity (for example, the person is registered
in another tenant), no account is created. The server emails a verify-to-join link to the
owner and the method returns `SignupResult::VerificationPending`.

The new password is checked against the tenant's password policy; a failure is a 400 with
`password_violations()`.

```rust
use authrs_client::{SignupOptions, SignupResult};

let result = client
    .signup("Jane", "Doe", "jane@example.com", "s3cr3t!", "s3cr3t!", SignupOptions::default())
    .await?;

// With a phone number on the identity:
// SignupOptions { mobile: Some("9876543210".into()), country_code: Some("+91".into()) }

match result {
    SignupResult::User(user) => println!("created membership {}", user.id),
    SignupResult::VerificationPending(p) => println!("{}", p.message), // check your email to join
}
```

### Verify to join — `verify_membership`

`verify_membership(token)` accepts the invite using the token from the verify-to-join email
and adds the existing identity as a member of the inviting tenant. The tenant is encoded in the
token, so **no `X-Tenant-ID`** is sent. Returns a `Membership` (`id`, `tenant_id`, `status`).

```rust
let membership = client.verify_membership("token-from-email").await?;
println!("joined {}", membership.tenant_id);
```

### Email or username and password

`login_email_password(email, password)` and `login_username_password(username, password)`
return a `LoginResult`: a session, an MFA challenge, or a forced password change (see
[Conventions](#conventions)). A wrong password is a 401; an account past its access expiry is a
403 `access_expired`.

```rust
let result = client.login_username_password("jdoe", "s3cr3t!").await?;
```

### One-time codes (email, SMS, WhatsApp)

Request a code on one channel, then verify it:

| Method | Sends the code by |
|---|---|
| `login_email_otp_request(email)` | email |
| `login_mobile_otp_request(mobile, country_code)` | SMS |
| `login_whatsapp_otp_request(mobile, country_code)` | WhatsApp |

`login_otp_verify(identifier, code, channel: OtpChannel)` completes the login and returns a
`LoginResult`. `identifier` is the email, or the mobile number, that the code was sent to;
`channel` is `OtpChannel::Email`, `OtpChannel::Sms` or `OtpChannel::WhatsApp`.

```rust
use authrs_client::OtpChannel;

client.login_whatsapp_otp_request("9876543210", "+91").await?;
let result = client.login_otp_verify("9876543210", "123456", OtpChannel::WhatsApp).await?;
```

### OAuth (Google, Microsoft)

`start_oauth(provider: OAuthProvider)` starts a sign-in for the client's tenant and returns an
`OAuthStart` (`authorization_url`, `state`). Keep `state` (for example in a signed cookie or
server-side session), then redirect the browser to `authorization_url`. The provider redirects
back to the tenant's configured `redirectUrl` (a page in your app) with `?code=…&state=…`.

`oauth_callback(provider, code, state)` completes the sign-in from that page. The tenant comes
from `state`, so **no `X-Tenant-ID`** is sent. It returns a `LoginResult`, so the account may
still require MFA.

```rust
use authrs_client::{LoginResult, OAuthProvider};

// 1. Start: store `start.state`, then redirect to `start.authorization_url`.
let start = client.start_oauth(OAuthProvider::Microsoft).await?;

// 2. In the redirect handler, with `code` and `state` from the query string:
if state != stored_state {
    // reject: state mismatch
}
match client.oauth_callback(OAuthProvider::Microsoft, &code, &state).await? {
    LoginResult::Success(s) => { /* signed in */ }
    LoginResult::MfaRequired(m) => { /* prompt, then client.validate_mfa(&m.mfa_token, code) */ }
    LoginResult::PasswordChangeRequired(p) => { /* client.force_change_password(..) */ }
}
```

Provider credentials are configured per tenant in the KV store (group `oauth`, key `google` or
`microsoft`) as a JSON value: `{ clientId, clientSecret, redirectUrl, tenant?, allowSignup? }`.
For Microsoft, `tenant` is `common` (default), `organizations`, `consumers`, or an Entra tenant
ID.

On the first sign-in, the provider account is linked to the existing identity with the same
email when the provider has **verified** that email. Otherwise a new password-less identity is
created, unless the tenant sets `allowSignup: false`.

### Forgotten password

`forgot_password(email)` sends a reset email. It operates on the **global identity**: the reset,
and the new password, apply in every tenant the identity belongs to, not just the current one.

`reset_password(token, new_password, retype_password)` sets the new password using the token
from that email. The password is checked against the tenant's policy.

```rust
client.forgot_password("jane@example.com").await?;
// later, from the reset page:
client.reset_password("reset-token-from-email", "newPass!", "newPass!").await?;
```

### Forced password change

When a login returns `LoginResult::PasswordChangeRequired`, the server has issued a
`change_token` instead of a session. This happens after an admin reset with
`force_password_change: true`, or when the tenant's stored policy has `enforce_on_login` and
the current password does not comply.

`force_change_password(change_token, new_password, retype_password)` sets the new password and
returns a `LoginResult`: a session, or an MFA challenge if the identity has MFA on. No bearer
token is sent (the change token travels in the body); `X-Tenant-ID` is. See
[Forced password change](#forced-password-change) for the full flow.

### Password policy (public)

`get_password_policy()` returns the client tenant's effective `PasswordPolicy` (stored, or the
server default). No token is needed, so signup, reset and change-password screens can show the
rules before the user submits. Tenant-scoped.

```rust
let policy = client.get_password_policy().await?;
// policy.min_length == Some(8), policy.block_common_passwords == Some(true), …
```

## Single sign-on across tenants

One person can belong to many tenants under **one identity and one credential**. These methods
are **not** tenant-scoped: none of them sends `X-Tenant-ID`. The user logs in once by email,
then picks a tenant, or moves between tenants, without re-entering the password.

| Method | Bearer | Returns |
|---|---|---|
| `login_identity(email, password)` | — | `IdentityLogin` (`identity_token`, `tenants`) |
| `identity_tenants(identity_token)` | identity token | `Vec<TenantMembership>` |
| `select_tenant(identity_token, tenant_id)` | identity token | `LoginResult` |
| `switch_tenant(session_token, tenant_id)` | session token | `LoginResult` |
| `session_tenants(token)` | session token | `SessionTenants` (`current_tenant_id`, `tenants`) |
| `logout_global(token)` | session token | `Value` |

- `login_identity` is a tenant-less login. The identity token is short-lived; exchange it with
  `select_tenant`.
- `identity_tenants` lists the identity's tenants again (for example, to rebuild a tenant
  picker).
- `select_tenant` exchanges the identity token for a session in the chosen tenant. The target
  tenant may still require MFA or a forced password change, so it returns a `LoginResult`.
- `switch_tenant` mints a session for another tenant the same identity belongs to, from an
  active session, with no re-authentication. Also a `LoginResult`.
- `session_tenants` lists the tenants of the session's identity, for a tenant switcher.
  (Rust-only; the TS client has no equivalent.)
- `logout_global` revokes **every** session of the identity across all its tenants ("log out
  everywhere").

```rust
use authrs_client::LoginResult;

// 1. Authenticate the identity (no tenant).
let login = client.login_identity("jane@example.com", "s3cr3t!").await?;
// login.tenants: [TenantMembership { tenant_id: "acme", status: "active" }, …]

// 2. Exchange the identity token for a session in the chosen tenant.
let session = match client.select_tenant(&login.identity_token, "acme").await? {
    LoginResult::Success(s) => s,
    other => todo!("complete MFA or password change: {other:?}"),
};

// 3. Later, hop to another tenant without re-authenticating.
let other = client.switch_tenant(&session.session_token, "globex").await?;
```

## Availability checks

Check whether an identifier is already registered. They need a session token and send
`X-Tenant-ID`. **Email and mobile are checked globally** (an identity handle is unique across all
tenants); **username is per-tenant**. Each returns `bool` — `true` when available.

| Method |
|---|
| `check_email_availability(token, email)` |
| `check_username_availability(token, username)` |
| `check_mobile_availability(token, mobile, country_code)` |

```rust
if !client.check_email_availability(&token, "jane@example.com").await? {
    eprintln!("email is already taken");
}
let free = client.check_mobile_availability(&token, "9876543210", "+91").await?;
```

## Session

All take a session token as bearer. None sends `X-Tenant-ID` except `logout_all`.

| Method | Returns | Notes |
|---|---|---|
| `validate_session(token)` | `SessionInfo` | 401 if the token is invalid or expired |
| `me(token)` | `Me` | session info plus the `User` profile |
| `change_password(token, current_password, new_password, retype_password)` | `Value` | policy-checked |
| `logout(token)` | `Value` | ends this session |
| `logout_all(token)` | `Value` | ends all the user's sessions in the client's tenant; **tenant-scoped** |
| `logout_global(token)` | `Value` | ends all the identity's sessions in every tenant (see [SSO](#single-sign-on-across-tenants)) |

`SessionInfo` carries `tenant_id`, `user_id`, `identity_id` (the same human across tenants),
`roles`, `permissions` and `expires_at`. `Me` carries the same apart from `tenant_id`, plus
`user`. Both also carry `actor_type` / `platform_user_id`, which identify a platform user's
entered session (see [Platform](#platform)).

```rust
let info = client.validate_session(&token).await?;
println!("{} in {} with {:?}", info.user_id, info.tenant_id, info.roles);

let me = client.me(&token).await?;
println!("{:?}", me.user.email);

client.change_password(&token, "oldPass!", "newPass!", "newPass!").await?;
client.logout(&token).await?;
```

`force_change_password` and `switch_tenant` are also session-area methods; they are described
under [Authentication](#forced-password-change) and [SSO](#single-sign-on-across-tenants).

## MFA

Authenticator-app TOTP (Google or Microsoft Authenticator, Authy, 1Password, …) with single-use
backup codes. MFA belongs to the **global identity**, so it applies in every tenant and to every
login method (password, OTP, OAuth, SSO). None of these methods sends `X-Tenant-ID`.

| Method | Token | Returns |
|---|---|---|
| `mfa_status(token)` | session | `MfaStatus` (`enabled`, `backup_codes_remaining`) |
| `enable_mfa(token)` | session | `MfaEnrollment` (`secret`, `otpauth_url`) |
| `verify_mfa(token, code)` | session | `MfaEnabled` (`enabled`, `backup_codes`) |
| `validate_mfa(mfa_token, code)` | MFA challenge token (in body) | `LoginSuccess` |
| `disable_mfa(token, code)` | session | `MfaDisabled` |
| `regenerate_backup_codes(token, code)` | session | `BackupCodes` |

- `enable_mfa` starts enrolment. Render `otpauth_url` as a QR code and show `secret` for manual
  entry. MFA is not on until `verify_mfa` succeeds.
- `verify_mfa` confirms enrolment with the first code from the app, turns MFA on and returns 10
  backup codes. **Show them once**: they cannot be retrieved later.
- `validate_mfa` completes a login that returned `LoginResult::MfaRequired`. `code` is the
  current 6-digit TOTP code or a backup code. The MFA token is valid for 5 minutes or 5
  attempts, and wrong codes count towards account lockout.
- `disable_mfa` and `regenerate_backup_codes` both require a current TOTP or backup code.

```rust
let status = client.mfa_status(&token).await?;
if status.enabled && status.backup_codes_remaining < 3 {
    let fresh = client.regenerate_backup_codes(&token, "123456").await?;
    // show fresh.backup_codes once
}
client.disable_mfa(&token, "123456").await?;
```

## Listing with RSQL

`list_users`, `list_roles`, `list_groups`, `list_group_members` and `list_permissions` take a
`&ListQuery` for filtering, sorting and pagination. Pass `&ListQuery::default()` for the
defaults.

| Field | Meaning |
|---|---|
| `q` | RSQL filter expression |
| `sort` | comma-separated fields; prefix a field with `-` for descending |
| `limit` | page size; default 50, clamped to 1000 |
| `offset` | rows to skip; default 0 |

**Filter syntax.** `field<op>value`, combined with `;` (AND) and `,` (OR), grouped with `( )`.

| Operator | Meaning | Field types |
|---|---|---|
| `==`, `!=` | equal, not equal (exact; `*` is not a wildcard) | all |
| `=gt=`, `=ge=`, `=lt=`, `=le=` | comparisons | timestamps, numbers |
| `=in=(a,b)`, `=out=(a,b)` | in / not in a list | all |
| `=like=`, `=ilike=` | SQL `LIKE` / case-insensitive `ILIKE` (`%` wildcard) | text |
| `=contains=`, `=starts=`, `=ends=` | case-insensitive substring, prefix, suffix | text |
| `=between=(a,b)` | inclusive range | timestamps, numbers |
| `=null=true`, `=null=false` | is null / is not null | all |

**Filterable and sortable fields** (camelCase, as on the wire):

| Endpoint | Fields | Default order |
|---|---|---|
| `list_users`, `list_group_members` | `id`, `identityId`, `firstName`, `lastName`, `email`, `username`, `mobile`, `countryCode`, `status`, `mfaEnabled`, `accessValidUntil`, `createdAt`, `updatedAt` | users: newest first; members: order joined |
| `list_roles` | `id`, `name`, `uid`, `parentRoleId` | `name` |
| `list_groups` | `id`, `name`, `uid`, `description` | `name` |
| `list_permissions` | `id`, `name`, `description` | `name` |

An unknown field, a sensitive field (such as `passwordHash`), a malformed expression, or an
operator that does not suit the field's type is rejected with a **422** (`invalid_filter`).

```rust
use authrs_client::ListQuery;

let page = client
    .list_users(
        &admin_token,
        &ListQuery {
            q: Some("status==active;email=ends=@acme.com".into()),
            sort: Some("-createdAt".into()),
            limit: Some(20),
            offset: Some(0),
        },
        false,
    )
    .await?;

// Never-expiring members created in 2025:
let q = "accessValidUntil=null=true;createdAt=between=(2025-01-01T00:00:00Z,2026-01-01T00:00:00Z)";
```

## Admin — Users

All admin methods need an admin session token and are tenant-scoped (they send `X-Tenant-ID`).
A `User` is a per-tenant membership of a global identity: `id` is the membership id,
`identity_id` is the shared identity; name, email, mobile and `mfa_enabled` come from the
identity, while `username`, `status` and `access_valid_until` are per-tenant.

### `create_user(token, &CreateUserParams)`

Creates a user. Every field is optional, so a user can be created with any combination of
identifiers (email, username or mobile). The password, if given, is checked against the policy.

```rust
use authrs_client::CreateUserParams;

let user = client
    .create_user(&admin_token, &CreateUserParams {
        first_name: Some("John".into()),
        last_name: Some("Smith".into()),
        email: Some("john@example.com".into()),
        password: Some("tempPass!".into()),
        retype_password: Some("tempPass!".into()),
        ..Default::default()
    })
    .await?;
```

### `list_users(token, &ListQuery, include_archived)`

Returns `Vec<User>`. Archived users are excluded unless `include_archived` is `true`. See
[Listing with RSQL](#listing-with-rsql).

```rust
let users = client.list_users(&admin_token, &ListQuery::default(), false).await?;
let everyone = client.list_users(&admin_token, &ListQuery::default(), true).await?;
```

### `archive_user(token, user_id)`

Soft-deletes a user (`is_archived` becomes `true`).

### `reset_user_password(token, user_id, new_password, retype_password, force_password_change)`

Sets a user's password without the current one. With `force_password_change: true`, the user's
next login returns `LoginResult::PasswordChangeRequired`.

```rust
client.reset_user_password(&admin_token, &user_id, "newPass!", "newPass!", false).await?;
// Require a change at next login:
client.reset_user_password(&admin_token, &user_id, "tempPass!", "tempPass!", true).await?;
```

### `set_access_validity(token, user_id, access_valid_until: Option<&str>)`

Sets (RFC 3339) or clears the user's access expiry. Once it passes, the user cannot log in and
gets a 403 `access_expired`. `None` removes the expiry.

```rust
client.set_access_validity(&admin_token, &user_id, Some("2026-12-31T23:59:59Z")).await?;
client.set_access_validity(&admin_token, &user_id, None).await?; // indefinite
```

### Roles and groups of a user

| Method | Returns |
|---|---|
| `list_user_roles(token, user_id)` | `Vec<Role>` — roles assigned directly |
| `assign_role(token, user_id, role_id)` | `Value` |
| `remove_role(token, user_id, role_id)` | `Value` |
| `list_user_groups(token, user_id)` | `Vec<Group>` |

## Admin — Roles

| Method | Returns |
|---|---|
| `create_role(token, name, parent_role_id: Option<&str>)` | `Role` |
| `list_roles(token, &ListQuery)` | `Vec<Role>` |
| `set_role_parent(token, role_id, parent_role_id: Option<&str>)` | `Value` |
| `get_role_hierarchy(token, role_id)` | `Vec<RoleAncestor>` (`id`, `name`, `uid`), root first |
| `list_role_permissions(token, role_id)` | `Vec<Permission>` |
| `attach_permission_to_role(token, role_id, permission_id)` | `Value` |
| `detach_permission_from_role(token, role_id, permission_id)` | `Value` |

- A role with a parent inherits every permission attached to its ancestors. `Role.parent_role_id`
  is `None` for root roles.
- `set_role_parent(…, None)` makes the role a root. Cycles are rejected by the server.
- Attaching or detaching a permission takes effect on the next request (the tenant's policy
  cache is evicted).

```rust
let editor = client.create_role(&admin_token, "editor", None).await?;
let junior = client.create_role(&admin_token, "junior-editor", Some(&editor.id)).await?;

let chain = client.get_role_hierarchy(&admin_token, &junior.id).await?; // [editor, junior-editor]
client.set_role_parent(&admin_token, &junior.id, None).await?;           // detach

client.assign_role(&admin_token, &user_id, &editor.id).await?;
client.attach_permission_to_role(&admin_token, &editor.id, &permission_id).await?;
```

## Admin — Groups

Groups collect users for shared role assignments, Cedar policy targeting and bulk operations.
Roles assigned to a group are inherited by all its members; their session payload includes the
full effective set.

| Method | Returns |
|---|---|
| `create_group(token, &CreateGroupParams)` | `Group` |
| `list_groups(token, &ListQuery)` | `Vec<Group>` |
| `get_group(token, group_id)` | `Group` |
| `update_group(token, group_id, &UpdateGroupParams)` | `Group` |
| `delete_group(token, group_id)` | `Value` |
| `add_user_to_group(token, group_id, user_id)` | `Value` |
| `list_group_members(token, group_id, &ListQuery)` | `Vec<User>` |
| `remove_user_from_group(token, group_id, user_id)` | `Value` |
| `assign_role_to_group(token, group_id, role_id)` | `Value` |
| `list_group_roles(token, group_id)` | `Vec<Role>` |
| `remove_role_from_group(token, group_id, role_id)` | `Value` |

- The group's `uid` (a slug) is derived from the name at creation. Renaming does **not** change
  the `uid`, so Cedar policies that reference the group keep working.
- `update_group` is a partial update: `None` fields are left unchanged; `description:
  Some(None)` clears the description.
- `delete_group` unlinks the members; roles inherited through the group drop out of their
  sessions at next login.
- `add_user_to_group` requires both to exist in the tenant. It and `assign_role_to_group` are
  idempotent.
- `list_group_members` returns full `User` records and accepts RSQL, so you can pick out a member
  with, say, `email==jane@example.com`.

```rust
use authrs_client::{CreateGroupParams, UpdateGroupParams};

let group = client
    .create_group(&admin_token, &CreateGroupParams {
        name: "Engineering".into(),
        description: Some("All engineering team members".into()),
    })
    .await?; // group.uid == "engineering"

let renamed = client
    .update_group(&admin_token, &group.id, &UpdateGroupParams {
        name: Some("Platform Engineering".into()),
        ..Default::default()
    })
    .await?; // renamed.uid is still "engineering"

client.add_user_to_group(&admin_token, &group.id, &user_id).await?;
client.assign_role_to_group(&admin_token, &group.id, &role_id).await?;
let members = client.list_group_members(&admin_token, &group.id, &ListQuery::default()).await?;
```

## Admin — Permissions

Permissions are Cedar policy documents that control which actions users (through their roles,
groups or directly) can perform on which resources.

| Method | Returns |
|---|---|
| `create_permission(token, &CreatePermissionParams)` | `Permission` |
| `list_permissions(token, &ListQuery)` | `Vec<Permission>` |
| `get_permission(token, permission_id)` | `Permission` |
| `delete_permission(token, permission_id)` | `Value` — also evicts the tenant's policy cache |
| `check_permission(token, user_id, resource, action: Option<&str>, context: Option<Value>)` | `PermissionCheckResult` |

### Permission documents

A `PermissionDocument` has a `version` (`"1.0"`) and a list of `PermissionStatement`s. Each
statement has:

- `sid` — required, an identifier for the statement;
- `effect` — `Effect::Allow` or `Effect::Deny` (sent lowercase; the server rejects `"Allow"`);
- `principals` — `role:<uid>`, `role:<name>`, `user:<uuid>`, `user:<email>`,
  `user:<username>`, or `*`;
- `actions` — action names, such as `getMaterials` or `run`;
- `resources` — resource paths (below);
- `conditions` — `Option<Vec<Value>>`; `None` or an empty list for none.

The document is validated before it is saved. Set `overwrite: Some(true)` to replace an existing
permission with the same name in place (an idempotent re-sync) instead of failing on the unique
name.

```rust
use authrs_client::{CreatePermissionParams, Effect, PermissionDocument, PermissionStatement};

let permission = client
    .create_permission(&admin_token, &CreatePermissionParams {
        name: "allow-editor-read-materials".into(),
        description: Some("Allow editors to read materials".into()),
        document: PermissionDocument {
            version: "1.0".into(),
            statements: vec![PermissionStatement {
                sid: "AllowEditorReadMaterials".into(),
                effect: Effect::Allow,
                principals: vec!["role:editor".into()],
                actions: vec!["getMaterials".into()],
                resources: vec!["service:core/package:manufacturing_core/table:materials".into()],
                conditions: Some(vec![]),
            }],
        },
        overwrite: None,
    })
    .await?;
```

### Resources and wildcards

Resource scopes:

| Scope | Path | Actions |
|---|---|---|
| table | `service:core/package:<pkg>/table:<tbl>` | derived CRUD and custom actions |
| saved query | `service:core/package:<pkg>/query:<id>` | `run` only |
| package view | `service:core/package:<pkg>/view:<id>` | `get` and `refresh` only |
| package | `service:core/package:<pkg>` | |
| service | `service:core` | |

A resource containing `*` is a pattern matched against the full resource path; `*` matches any
characters, including `/`. The action must still match exactly.

| Resource | Covers |
|---|---|
| `service:core/package:pkg/query:sample` | only that query |
| `service:core/package:pkg/query:*` | every query in `pkg` |
| `service:core/package:pkg/view:sample` | only that view |
| `service:core/package:pkg/view:*` | every view in `pkg` |
| `service:core/package:pkg/*` | everything in `pkg` (tables, columns, queries, views) |
| `service:core/*` | everything in the service |
| `*` | any resource |

Deny statements win over allow, so a wildcard allow can be narrowed by an exact deny, and vice
versa.

```rust
// Let everyone run every saved query in architect-sdk's standalone (_default) query set.
client
    .create_permission(&admin_token, &CreatePermissionParams {
        name: "run-all-queries".into(),
        description: None,
        document: PermissionDocument {
            version: "1.0".into(),
            statements: vec![PermissionStatement {
                sid: "RunAllQueries".into(),
                effect: Effect::Allow,
                principals: vec!["*".into()],
                actions: vec!["run".into()],
                resources: vec!["service:core/package:_default/query:*".into()],
                conditions: None,
            }],
        },
        overwrite: Some(true),
    })
    .await?;
```

### Checking a decision — `check_permission`

Evaluates the Cedar policy for a user against a resource. `context` defaults to `{}`.

- With `Some(action)`, it checks one action: the result has `action` and `allowed` set.
- With `None`, it checks every action for the resource scope: the result has `decisions`, a
  map of action name to `bool`.

```rust
let resource = "service:core/package:manufacturing_core/table:materials";

let one = client
    .check_permission(&admin_token, &user_id, resource, Some("getMaterials"), None)
    .await?;
if one.allowed == Some(true) { /* … */ }

let all = client.check_permission(&admin_token, &user_id, resource, None, None).await?;
for (action, allowed) in all.decisions.unwrap_or_default() {
    println!("{action}: {allowed}");
}
```

## Admin — Packages

### `sync_package(token, &PackageSyncParams)`

Registers or updates a package's tables and custom actions, rebuilds the Cedar schema and evicts
all policy caches. Standard CRUD actions (`getMaterials`, `postMaterials`, …) are derived from
the table names. architect-sdk calls this after installing a package.

List tables that have an `extensible` JSON column in `extensible_tables` (a subset of
`tables`); Authrs derives `get`/`put`/`deleteExtensibleFields<Table>` actions for them. Returns
`Value`.

```rust
use authrs_client::PackageSyncParams;

client
    .sync_package(&admin_token, &PackageSyncParams {
        package_id: "manufacturing_core".into(),
        tables: vec!["materials".into(), "bom_headers".into(), "bom_lines".into()],
        extensible_tables: Some(vec!["materials".into()]),
        custom_actions: Some(vec!["approveBom".into(), "rejectBom".into()]),
    })
    .await?;
```

### `list_package_actions(token)`

Returns `PackageActions`: `packages` (each a `PackageInfo` with `package_id`, `tables` and
derived `actions`) and `builtin_actions`. Useful for building a permission editor or
discovering the available Cedar actions.

`builtin_actions` are declared for every tenant without any sync, each scoped to one resource
type:

- `run` applies only to saved-query resources (`service:<svc>/package:<pkg>/query:<id>`).
- `get` and `refresh` apply only to view resources (`service:<svc>/package:<pkg>/view:<id>`).
  architect-sdk checks `get` for reading a view-backed entity and its materialised-refresh
  status, and `refresh` for refreshing a materialised view. Views are never registered by
  package sync; grant these actions on the view resource directly.

Do not pass built-in actions as `custom_actions`. Older servers omit the field (`None`) or list
only `run`.

```rust
let actions = client.list_package_actions(&admin_token).await?;
for pkg in &actions.packages {
    println!("{}: {:?}", pkg.package_id, pkg.actions);
}
for b in actions.builtin_actions.unwrap_or_default() {
    println!("{} on {}", b.action, b.resource_type);
}
```

## Admin — Password policy

Per-tenant password rules, applied by signup, password reset and change, forced change, and
admin create and reset. `None` fields take the server defaults (`min_length` 8, `max_length`
128, `block_common_passwords` and `enforce_on_login` on, everything else off). With
`enforce_on_login`, a user whose current password does not meet a **stored** policy gets
`LoginResult::PasswordChangeRequired` at login.

| Method | Returns |
|---|---|
| `get_password_policy()` | `PasswordPolicy` — public, see [Authentication](#password-policy-public) |
| `get_admin_password_policy(token)` | `PasswordPolicyResponse` (`policy`, `configured`) |
| `set_password_policy(token, &PasswordPolicy)` | `PasswordPolicyResponse` |
| `delete_password_policy(token)` | `PasswordPolicyResponse` — reverts to the server default |

`configured == false` means the tenant has no stored policy and the server default applies.
`set_password_policy` replaces the whole policy, and fails with a 400 for contradictory
settings such as `min_length > max_length`. A rejected password lists each failed rule in
`err.password_violations()`; the README has an example.

```rust
use authrs_client::PasswordPolicy;

client
    .set_password_policy(&admin_token, &PasswordPolicy {
        min_length: Some(12),
        require_uppercase: Some(true),
        require_digit: Some(true),
        disallow_user_info: Some(true),
        ..Default::default()
    })
    .await?;

let current = client.get_admin_password_policy(&admin_token).await?;
if !current.configured { /* server default in effect */ }
```

## Admin — KV store

A tenant-scoped key–value store for per-tenant configuration (for example the `oauth` group
used by [OAuth](#oauth-google-microsoft)). Values are strings; store JSON as a string.

| Method | Returns |
|---|---|
| `list_kv_keys(token)` | `Vec<KvEntry>` (`group_key`, `key`, `value`) |
| `get_kv_value(token, group_key, key)` | `KvEntry` |
| `set_kv_value(token, group_key, key, value)` | `KvEntry` — creates or updates |
| `delete_kv_value(token, group_key, key)` | `Value` |

```rust
client.set_kv_value(&admin_token, "config", "theme", "dark").await?;
let entry = client.get_kv_value(&admin_token, "config", "theme").await?;
assert_eq!(entry.value, "dark");
client.delete_kv_value(&admin_token, "config", "theme").await?;
```

## Platform

**Platform users** — operators above tenants, with mandatory MFA, tenant assignments and an
audited "enter tenant" — are covered in the README's
[Platform users](../README.md#platform-users) section.

**Global roles and permissions** (authrs ≥ 0.1.16) are defined once on the platform and
visible in every tenant, where they are read-only and come back with `global: true` on `Role`
and `Permission` (from `list_roles`, `list_role_permissions`, `platform_tenant_roles`). A
tenant assigns them to users and groups, uses them as parents of its own roles, and may
attach its own permissions to them (those apply only in that tenant). Global permissions
attach to global roles and apply everywhere; their principals are `role:<global uid>` or `*`.
A role uid is unique across global and tenant roles, and global uids are accepted in platform
assignments and `enter_tenant`, so a new tenant can be entered and staffed before it has any
roles of its own.

All take a platform token and send no `X-Tenant-ID`; reads need `roles:read`, changes
`roles:write`:

| Method | Returns |
|---|---|
| `list_global_roles(token, &ListQuery)` | `Vec<Role>` |
| `create_global_role(token, name, parent_role_id: Option<&str>)` | `Role` |
| `delete_global_role(token, role_id)` | `Value` |
| `set_global_role_parent(token, role_id, parent_role_id: Option<&str>)` | `Value` |
| `get_global_role_hierarchy(token, role_id)` | `Vec<RoleAncestor>` |
| `list_global_role_permissions(token, role_id)` | `Vec<Permission>` |
| `attach_global_permission(token, role_id, permission_id)` | `Value` |
| `detach_global_permission(token, role_id, permission_id)` | `Value` |
| `create_global_permission(token, &CreatePermissionParams)` | `Permission` |
| `list_global_permissions(token, &ListQuery)` | `Vec<Permission>` |
| `get_global_permission(token, permission_id)` | `Permission` |
| `delete_global_permission(token, permission_id)` | `Value` |

```rust
let operator = client.create_global_role(&platform_token, "Operator", None).await?;
let admin = client.create_global_role(&platform_token, "Admin", Some(&operator.id)).await?;
client.enter_tenant(&platform_token, "new_customer", "Set up", Some(&["admin".into()])).await?;
```

**Legacy builder listing.** `list_tenants(token)` returns every tenant on the server as
`Vec<Tenant>` (`id`, `name`, `status`, `created_at`). It is restricted to a session in the
builder tenant that holds an allowed builder role; other callers get a 403. It sends
`X-Tenant-ID`, so the client's `tenant_id` must be the builder tenant. Platform users use
`platform_tenants` instead.

## Common patterns

### Store the session token after login

Keep the token where your application keeps per-user state (a server-side session, an
encrypted cookie, a keychain). Store `expires_at` with it if you want to refresh proactively.

```rust
use authrs_client::LoginResult;

if let LoginResult::Success(s) = client.login_email_password(email, password).await? {
    store.save(&s.session_token, &s.expires_at)?; // your storage
}
```

### Single sign-on across tenants

```rust
let login = client.login_identity(email, password).await?;

let tenant_id = match login.tenants.as_slice() {
    [only] => only.tenant_id.clone(),
    _ => choose_tenant(&login.tenants)?, // your tenant picker
};

match client.select_tenant(&login.identity_token, &tenant_id).await? {
    LoginResult::Success(s) => store.save(&s.session_token, &s.expires_at)?,
    LoginResult::MfaRequired(m) => { /* see "MFA login flow" */ }
    LoginResult::PasswordChangeRequired(p) => { /* see "Forced password change" */ }
}
```

### Route guard

Validate the bearer token on each request with `validate_session`. A 401 from Authrs means the
token is invalid or expired; any other error is an upstream failure and should not be reported
to the caller as "unauthorised".

A plain function you can call from any framework:

```rust
use authrs_client::{AuthrsClient, Error, SessionInfo};

pub enum Rejection {
    Unauthorized,
    Upstream(Error),
}

pub async fn authenticate(
    client: &AuthrsClient,
    authorization: Option<&str>,
) -> Result<SessionInfo, Rejection> {
    let token = authorization
        .and_then(|h| h.strip_prefix("Bearer "))
        .ok_or(Rejection::Unauthorized)?;
    match client.validate_session(token).await {
        Ok(info) => Ok(info),
        Err(e) if e.status() == Some(401) => Err(Rejection::Unauthorized),
        Err(e) => Err(Rejection::Upstream(e)),
    }
}
```

Wired into axum as middleware, putting the `SessionInfo` in the request extensions for handlers
to read with `Extension<SessionInfo>`:

```rust
use axum::{extract::{Request, State}, http::{header, StatusCode}, middleware::Next, response::Response};

async fn require_session(
    State(client): State<AuthrsClient>,
    mut req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let auth = req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let info = authenticate(&client, auth.as_deref()).await.map_err(|r| match r {
        Rejection::Unauthorized => StatusCode::UNAUTHORIZED,
        Rejection::Upstream(_) => StatusCode::BAD_GATEWAY,
    })?;
    req.extensions_mut().insert(info);
    Ok(next.run(req).await)
}

// let app = Router::new()
//     .route("/api/things", get(list_things))
//     .layer(axum::middleware::from_fn_with_state(client.clone(), require_session));
```

Check `info.permissions` or `info.roles` in the handler, or call `check_permission` for a
resource-level decision.

### OTP login flow

```rust
use authrs_client::OtpChannel;

// 1. Request a code.
client.login_email_otp_request("user@example.com").await?;

// 2. The user types the code from the email.
let result = client
    .login_otp_verify("user@example.com", &user_entered_code, OtpChannel::Email)
    .await?; // a LoginResult — may still need MFA
```

### MFA login flow

Any login-style method can return an MFA challenge.

```rust
let session = match client.login_email_password(email, password).await? { // or OTP / OAuth / select_tenant
    LoginResult::Success(s) => s,
    LoginResult::MfaRequired(m) => {
        // Ask for the authenticator code (or a backup code).
        client.validate_mfa(&m.mfa_token, &totp_code).await?
    }
    LoginResult::PasswordChangeRequired(_) => todo!("see Forced password change"),
};
// session.session_token is a full session
```

### Authenticator enrolment

```rust
let enrolment = client.enable_mfa(&session_token).await?;
// Show a QR code of enrolment.otpauth_url and enrolment.secret; the user scans it
// and types the first code.
let enabled = client.verify_mfa(&session_token, &first_code).await?;
// Show enabled.backup_codes once — they cannot be retrieved later.
```

### Forced password change

`force_change_password` itself returns a `LoginResult`, because an identity with MFA on still
has to pass the MFA challenge after setting the new password.

```rust
let session = match client.login_email_password(email, temporary_password).await? {
    LoginResult::Success(s) => s,
    LoginResult::PasswordChangeRequired(p) => {
        // Show a change-password screen, then:
        match client.force_change_password(&p.change_token, &new_password, &new_password).await? {
            LoginResult::Success(s) => s,
            LoginResult::MfaRequired(m) => client.validate_mfa(&m.mfa_token, &totp_code).await?,
            LoginResult::PasswordChangeRequired(_) => unreachable!("password was just changed"),
        }
    }
    LoginResult::MfaRequired(m) => client.validate_mfa(&m.mfa_token, &totp_code).await?,
};
```

[`AuthrsClient`]: https://docs.rs/authrs-client/latest/authrs_client/struct.AuthrsClient.html
[`LoginResult`]: https://docs.rs/authrs-client/latest/authrs_client/enum.LoginResult.html
