# Changelog

All notable changes to Waymark. A release is a `v*` tag on `main`, which
deploys it (README, "Releasing"); merging to `main` only checks.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and Waymark adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html)
loosely: pre-1.0, a minor for features, a patch for fixes.

## [Unreleased]

### Added

- Repeats on the month's last day: a monthly or yearly todo or event
  starting on a month's last day can keep to it ("On the month's last
  day": 30 April, then 31 May, 30 June).

## [0.1.0] - 2027-01-02

The first tagged release: what's live at waymark.thombruce.com, deployed
from `main` until now.

### Added

- Todos: a checklist with sub-tasks (five levels), due dates, repeats
  (every…, from its date, each one owed or skipping missed ones; or after
  it's done), places and kinds of place, events, amounts, start dates
  ("Not yet").
- Views: the list, the board, the calendar (with repeats projected), the
  map by day, places with their checklists, events; the same over SSH.
- Money: amounts on todos and events, in the account's currency.
- Accounts by command (sign-up closed), on Sherwood 0.13.
