# cpt-console says what it refused, answers 503 when it cannot serve, and has a health route

## Before

The console's server wrote nothing about the requests it refused or failed, dropped a connection without an answer when it had too many or could not start a thread, answered `500` with a bare "poisoned" once an internal lock was lost, and never timed out a write to a browser that stopped reading.

## Now

- **One line on stderr for each request answered 4xx or 5xx**, and for each connection that could not be accepted: `cpt-console: 403 POST /api/act: <reason>`. Only the status, the method and the path (without its query string) are written, cut to a short length with control characters removed; the reason is written for `5xx`, `403` and requests that could not be read. The key, the query string, the headers and the body are never written.
- **`503`** with a JSON error instead of a dropped connection when the console is at its connection limit or cannot start a thread.
- **A lost internal lock** answers `503` and says `restart cpt-console`; the console does not mend itself.
- **Writes time out after 30 seconds**, so a browser that stops reading does not hold a thread.
- **`GET /api/health`** answers `{"ok":true}`, or `503` when the console must be restarted. It needs the console's key like every `/api/` route, so it tells nothing to a page or program that does not already hold the key. It runs no cpt command.

Nothing that passed before is refused now. See [projects/console/README.md](../../projects/console/README.md).
