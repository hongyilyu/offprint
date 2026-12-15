# Multi-user Google Reader API service

## First release

Build a self-hosted feed reader with a client-rendered React web app and a Google Reader-compatible API for NetNewsWire and Newsboat. Each distinct feed URL has one refresh schedule and one stored copy of each article. Each account controls its own subscriptions, folders, read status and stars across all three clients.

## Deliverables

| Area | First-release behavior |
| --- | --- |
| Accounts | An operator can create an account and issue or revoke native client credentials. Browser users sign in to a cookie session stored in PostgreSQL. Native clients use `ClientLogin`, Google Reader authentication and write tokens. |
| Web reader | React renders the reading list, folders, subscriptions and articles in the browser. Inertia renders each page from the props the server sends for its address, so direct links, reloads and navigation need no client-side router. Users can manage feeds and change read or starred status from the web app. |
| Subscriptions | A user can subscribe by feed URL, rename a subscription, organize it into folders and unsubscribe. The full URL, including its query string, identifies the shared feed. Concurrent subscriptions to the same URL create one feed record. |
| Reading and sync | Clients can list subscriptions, folders and unread counts, page through feed, folder, reading-list and starred streams, and retrieve article bodies by ID. A user can mark articles read or unread, star or unstar them, and mark a stream read up to a cutoff. Each lookup and mutation uses the authenticated account’s subscriptions. |
| Feed polling | A built-in server tick reads due, subscribed feeds from PostgreSQL and fetches them with bounded concurrency. It awaits the batch and records each feed’s next refresh or retry time. It parses RSS, Atom and JSON Feed and preserves article IDs and reading state across retries. |
| Runtime | Ship one container image running one Laravel Rust executable. Embed the built web assets and migrations in that executable. The same process serves the browser, the Reader API and the polling tick. It parses and sanitizes each fetched feed in a short-lived child process of the same executable, under memory and CPU limits, and that child serves nothing. The child needs Linux (`/proc` and `RLIMIT_DATA`), as the image is, so polling doesn't run on macOS. PostgreSQL is the only external infrastructure dependency and holds all durable state. |
| Railway deployment | Run one always-on app replica with Serverless disabled and connect it to PostgreSQL through `DATABASE_URL`. Listen on the port Railway routes to, use `/up` for the health check, and run migrations from the same image before rollout. |

## Acceptance criteria

1. NetNewsWire signs in, follows a continuation and retrieves article bodies by ID. Newsboat signs in and opens a feed stream directly. Both display the same seeded article. Marking it read or starred in one client appears in the other after sync.
2. Two accounts subscribing concurrently to the same URL produce one feed record, two subscriptions and one upstream request for a successful scheduled refresh. A second account’s unread count and stars remain independent.
3. A batch of 1,000 item IDs is processed in full. Fetching or changing an item by ID requires a subscription to its feed.
4. Replaying a feed response preserves article IDs and reading state. A publisher’s HTTP 304 response leaves stored articles untouched. Unsubscribing one account leaves the other able to sync, and polling stops after the last unsubscribe.
5. Restart the server with an overdue feed. The startup tick picks it up using its saved next-fetch time. A slow refresh finishes before the next tick begins.
6. Open a feed by direct browser URL and reload it. The React reader displays the feed, and a star changed in the browser appears in the same account’s native client after sync. Missing API routes return API errors.
7. Deploy the image with PostgreSQL, run its migrations and pass the HTTP health check. Replacing the app container preserves accounts, sessions, articles and reading state. Overlapping deployments coordinate polling through the same database.

## Delivery order

First prove two-account sync against seeded articles. Then connect the shared poller and subscription editing. Build the React reader on the same account-scoped operations. Package the frontend and backend together and run the acceptance checks against the deployed service with the browser and both native clients. The v1 scope assumes operator-managed accounts.
