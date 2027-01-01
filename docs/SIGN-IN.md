# Ways to sign in
People manage theirs under Profile → Security. Administrators switch each on or off under **Admin → Sign-in**; Cloudy refuses a change that would
leave no administrator able to sign in.

- **Password**, optionally with two-factor codes.
- **Passkeys:** a fingerprint, face, PIN or security key instead of a password. Add one under Profile → Security. The
  device must verify you; a passkey sign-in does not also ask for a code. Needs HTTPS (or `localhost`), and a passkey
  works only on the address it was made on, so changing `PUBLIC_ORIGIN` means adding them again.
- **Single sign-on (OpenID Connect):** e.g. Google, Authentik, Keycloak.

## Adding a single sign-on provider
1. At the provider, make a web application (OAuth/OIDC client) with the redirect address Cloudy shows.
2. In Cloudy, give its name, issuer URL (must be `https`), client ID and secret.

An existing account is **never** joined to a provider by matching email addresses: each person signs in first and
connects the provider under Profile → Security. New accounts are made only with a valid invite, or when open sign-up
is on. Two-factor codes are left to the provider.

An administrator setting a new password for someone also removes their passkeys and connections.

## Locked out
If the only way in was a provider or passkeys and it stopped working:

    docker compose run --rm app reset-signin

turns password sign-in back on.
