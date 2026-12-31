# Google sign-in

Daze connects to Google Calendar directly from each device using an OAuth client configured at build time. When no client ID is configured, the app runs normally and reports in Settings > Accounts that Google sign-in is not set up.

## Client ID

The build reads the OAuth client ID from the `DAZE_GOOGLE_CLIENT_ID` build setting. Add it to `apple/Config/Local.xcconfig` (git-ignored):

```
DAZE_GOOGLE_CLIENT_ID = 1234567890-abcdef.apps.googleusercontent.com
```

Create an **iOS**-type OAuth client for the app's bundle ID in a Google Cloud project with the Google Calendar API enabled. The same client ID works for the macOS app and for debug builds, whose bundle ID differs, because the OAuth authorization request does not include the bundle ID. It requires no client secret and no custom URL scheme registration; Daze derives the redirect URI directly from the client ID.

## Scopes

Requested OAuth scopes (all under `https://www.googleapis.com/auth/`):

| Scope | Effect if omitted |
| --- | --- |
| `calendar.calendarlist` | Sign-in fails: Daze cannot list calendars. |
| `calendar.events` | Sign-in fails: Daze cannot read or modify events. |
| `calendar.calendars` | Cannot create, rename, or delete calendars. |
| `calendar.acls` | Cannot view or modify calendar sharing permissions. |

The account page in Settings lists any declined scopes and offers to re-request them.

## Sign-in flow

The Rust core builds the authorization URL and validates the callback; `SystemSignInBrowser` presents the page using `ASWebAuthenticationSession`. On macOS this opens the default browser (or Safari if the default browser does not support it), and on iPhone it opens a secure browser sheet. Using `ASWebAuthenticationSession` rather than launching an external browser with a registered URL scheme has three advantages:

- The OS delivers the redirect only to the requesting session; other apps claiming the same scheme cannot intercept it.
- The app is notified if the user cancels or closes the page, preventing hung sign-in flows.
- A single implementation covers macOS and iPhone and uses a real browser (Google rejects embedded web views).

Google documents this redirect for its own sign-in library on both platforms rather than for custom flows, though it works in practice: a real sign-in on macOS with an iOS-type client succeeded. The iPhone app has not yet been tested with a live account.

Credentials are stored in the Keychain. "Sign out on this Mac" removes the local credentials; "Everywhere" also revokes Daze's OAuth grant with Google, signing out every device using the same project.

## Error reference

| Google error | Cause |
| --- | --- |
| `access_denied`, "has not completed the Google verification process" | The project is still in Testing mode and the account is not listed as a test user. |
| `redirect_uri_mismatch` or `invalid_request` | The OAuth client is not of type iOS. |
| `org_internal` | The project only allows accounts within its own organization. |
| `admin_policy_enforced` | A Google Workspace administrator blocks the app. |
