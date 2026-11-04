import { Router } from "express";
import u from "@/utils";

export default Router().get("/", (req, res) => {
  const { oidc } = u.sso.runtime(req);
  res.json({
    issuer: oidc.issuer,
    authorization_endpoint: `${oidc.issuer}/authorize`,
    token_endpoint: `${oidc.issuer}/token`,
    userinfo_endpoint: `${oidc.issuer}/userinfo`,
    jwks_uri: `${oidc.issuer}/jwks`,
    revocation_endpoint: `${oidc.issuer}/revoke`,
    introspection_endpoint: `${oidc.issuer}/introspect`,
    end_session_endpoint: `${oidc.issuer}/logout`,
    response_types_supported: ["code"],
    response_modes_supported: ["query"],
    grant_types_supported: ["authorization_code", "refresh_token"],
    subject_types_supported: ["public"],
    id_token_signing_alg_values_supported: ["ES256"],
    token_endpoint_auth_methods_supported: ["client_secret_basic", "none"],
    code_challenge_methods_supported: ["S256"],
    scopes_supported: ["openid", "profile", "email", "offline_access", "coda.gateway", "coda.workbench"],
  });
});
