# Changelog

User-facing changes to Daze for Mac. Each version's section is displayed in the in-app update
preview before installation. Based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

<!-- Add entries here. At release, put the "## [x.y] - YYYY-MM-DD" heading below this comment. -->

## [1.2] - 2027-01-01

### Added

- Copy without guests, in an event's menu, creates an independent copy of an event without its
  guests. For invitations, the copy can be kept alongside the invitation or replace it.
- The editor indicates when edits to an invitation apply only to your calendar.

### Changed

- The update notice now has a What’s new button that shows the release notes.
- Daze asks before emailing guests or an organizer when you save, drag, or delete an event, and
  sends no emails unless you choose to. For iCloud events, it warns that iCloud notifies them
  automatically.

### Fixed

- Changing this and following events of a Google invitation no longer invites its guests again.

## [1.1] - 2027-01-01

### Changed

- Notification actions now group snooze durations from shortest to longest, with Dismiss last.
- Adding a device no longer shows a "New device" banner on other devices. Settings > Sync lists
  every device and when it was added.
- Synced mirroring rules activate automatically without prompting to confirm the source calendar.
- Mirroring rules can be synced across devices or kept local to one device. Separate rules targeting
  the same calendars on different devices no longer create duplicate copies.
- Mirroring rules now include an inline enable switch in the list; select a rule to edit or delete it.
- Scrolling lists, month view, the time grid, editors, and multi-day events extending beyond the
  visible range now fade smoothly at clipped edges.
- When reminders are scrolled below the visible area in the sidebar, their heading and remaining
  count remain pinned at the bottom; clicking it scrolls to the reminders section.
- Reminders now share horizontal space with overlapping events instead of covering them. When too
  many items overlap to fit cleanly, excess items collapse into "+N more".

### Fixed

- Clarified the description under a calendar's Alerts switch so it accurately describes disabling alerts.
- Fixed clipping on the left edge of the current-time label next to the day column.
- Fixed month view jumping to another year when the window height changes.
- Fixed horizontal alignment of the Address and Name fields when adding a subscribed calendar.

## [1.0] - 2026-12-31

The first release of Daze for Mac: a calendar for Google, iCloud, local, and subscribed calendars,
with flexible alert rules and end-to-end encrypted sync. New versions show up in the corner of the
window.
