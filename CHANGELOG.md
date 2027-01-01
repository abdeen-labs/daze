# Changelog

Changes to Daze for Mac, written for the people who use it. The update pill shows a version's section
before it installs. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

<!-- Add entries here. At release, put the "## [x.y] - YYYY-MM-DD" heading below this comment. -->

### Changed

- A notification's options list the snoozes together, from shortest to longest, with Dismiss last.
- Adding a device no longer puts a "New device" notice on your other devices. Settings > Sync still
  lists every device and when it was added.
- A mirroring rule from another device starts working without asking you to confirm its calendar.
- Each mirroring rule can sync with your other devices or stay on the one you made it on. Two devices
  with their own rules for the same calendars no longer copy an event twice.
- Mirroring rules have a switch in the list, and clicking a rule opens it. Delete is inside the rule.
- Scrolling lists, the month view, the time grid, and the editors fade where they continue instead of being cut off,
  and so do events that go on past the days on screen.
- Reminders in the sidebar stay within reach: while they are further down, their heading and count
  stay at the bottom, and clicking it scrolls to them.
- Reminders sit beside overlapping events instead of covering them. When many events overlap, Daze
  shows as many as fit and lists the rest under "+N more".

### Fixed

- The description under a calendar's Alerts switch now says what turning it off does. It used to read
  as if turning alerts on silenced them.
- The current time beside the day is no longer cut off at its left edge.
- Month view no longer jumps to another year when its height changes.
- The Address and Name fields line up when you add a calendar from a link.

## [1.0] - 2026-12-31

The first release of Daze for Mac: a calendar for Google, iCloud, local, and subscribed calendars,
with flexible alert rules and end-to-end encrypted sync. New versions show up in the corner of the
window.
