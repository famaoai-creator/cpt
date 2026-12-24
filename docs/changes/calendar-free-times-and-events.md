# The calendar connector finds free times and can add an event

`projects/calendar` was read only. It now also has `find_free`, and events carry `join_url` when they have an online meeting. Add `find_free` to the connection's `reads` to use it.

`create_event` is offered only when you set `CALENDAR_WRITE = "create"`; without it the connector still cannot write. It adds to your own calendar, invites nobody and refuses a time that is taken. It needs `effects = { "create_event" = "reversible" }` and a token that may write events. See [projects/calendar](../../projects/calendar/README.md).
