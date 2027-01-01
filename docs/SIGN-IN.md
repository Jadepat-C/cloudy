# Ways to sign in
People manage theirs under Profile → Security. Administrators switch each on or off under **Admin → Sign-in**; Cloudy refuses a change that would
leave no administrator able to sign in.

- **Password**, with the username or a confirmed email address, optionally with two-factor codes.
- **Passkeys:** a fingerprint, face, PIN or security key instead of a password. Add one under Profile → Security. The
  device must verify you; a passkey sign-in does not also ask for a code. Needs HTTPS (or `localhost`), and a passkey
  works only on the address it was made on, so changing `PUBLIC_ORIGIN` means adding them again.
- **Single sign-on (OpenID Connect):** e.g. Google, Authentik, Keycloak.

## Adding a single sign-on provider
1. At the provider, make a web application (OAuth/OIDC client) with the redirect address Cloudy shows.
2. In Cloudy, give its name, issuer URL (must be `https`), client ID and secret.

### Google
In the [Google Cloud console](https://console.cloud.google.com/auth/clients) create an OAuth client of type
**Web application** and add the redirect address Cloudy shows. Then in Cloudy choose **Add Google** and paste the
client ID and secret. While the Google app is in testing, add each person as a test user there.

### Which account a sign-in reaches
A provider account connected under Profile → Security always reaches that account. Otherwise it is matched by email
address, and connected, only when the provider says the address is verified **and** Cloudy knows it is the person's.
It is not matched for accounts with two-factor codes, or from providers shared by many organisations (Microsoft
"common"). New accounts are made only with a valid invite, or when open sign-up is on. Two-factor codes are left to
the provider.

## Email addresses
An address counts for signing in, password links and matching a provider once it is **confirmed**: an administrator
saved it, or the person opened the link Cloudy emailed to it. After upgrading, administrators' addresses are already
confirmed; others confirm under Profile → Notifications, or an administrator saves theirs under Admin → Users → Edit.

## Forgotten passwords
With email set up (Admin → Email), **Forgot password?** on the sign-in page sends a link that works once, for an hour.
Choosing a password this way signs the account out everywhere; two-factor codes are still asked for.

## Managing accounts (administrators)
Under **Admin → Users**: create an account with a password or an emailed link, change the name and email, set a
password (optionally to be changed at the next sign-in), email a password link, reset two-factor, sign out everywhere,
deactivate, or delete. Deleting erases no files: they move into a folder in another person's files.

An administrator setting a new password for someone also removes their passkeys and connections.

## Locked out
If the only way in was a provider or passkeys and it stopped working:

    docker compose run --rm app reset-signin

turns password sign-in back on.
