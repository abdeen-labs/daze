# Google sign-in

Daze talks to Google Calendar directly from each device, with an OAuth client that belongs to
whoever builds the app. Until a build has a client ID it works as usual and says in Settings >
Accounts that Google sign-in isn't set up.

## The client ID

The build reads the OAuth client's ID from the build setting `DAZE_GOOGLE_CLIENT_ID`. Put yours
in `apple/Config/Local.xcconfig`, which git ignores:

```
DAZE_GOOGLE_CLIENT_ID = 1234567890-abcdef.apps.googleusercontent.com
```

The client has to be of Google's type **iOS**, made for the app's bundle ID, in a project with
the Google Calendar API enabled. The same client serves the Mac app. It has no secret, and
there is no URL scheme to register: Daze derives the redirect from the client ID.

## What Daze asks for

Scopes, all under `https://www.googleapis.com/auth/`:

| Scope | Without it |
| --- | --- |
| `calendar.calendarlist` | Signing in fails: Daze can't see which calendars there are. |
| `calendar.events` | Signing in fails: Daze can't read or change events. |
| `calendar.calendars` | You can't create calendars, or rename or delete your own. |
| `calendar.acls` | You can't see or change who a calendar is shared with. |

An account's page in Settings lists what was left out and offers to ask again.

## How signing in works

The engine makes the address of Google's page and checks what comes back; `SystemSignInBrowser`
shows the page with `ASWebAuthenticationSession`. On the Mac that is the default browser, or
Safari if the default one doesn't support it, and on iPhone a secure browser sheet. The reasons for it over
opening the browser and registering a URL scheme:

- The system gives the redirect only to the session that asked. Another app that claims the same
  scheme never sees it.
- The app learns when the page was closed, so a sign-in never hangs.
- One implementation serves the Mac and iPhone, and it is a real browser. Google refuses web
  views inside apps.

Google documents this redirect for its own sign-in library on both platforms. It doesn't
describe a hand-written flow with the same redirect, but it works: a real sign-in on the Mac with an iOS-type client succeeded. The iPhone app
hasn't been tried with a real account yet.

The login is kept in the Keychain. "Sign out on this Mac" forgets it here; "Everywhere" also has
Google end Daze's access, which signs out every device that uses the same project.

## If Google shows an error

| Google says | Cause |
| --- | --- |
| `access_denied`, "has not completed the Google verification process" | The project is still in Testing and this account isn't on its test-user list. |
| `redirect_uri_mismatch` or `invalid_request` | The client isn't of type iOS. |
| `org_internal` | The project only allows accounts of its own organization. |
| `admin_policy_enforced` | A Workspace administrator blocks the app. |
