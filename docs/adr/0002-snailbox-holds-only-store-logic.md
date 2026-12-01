---
status: accepted
---

# snailbox holds only Store logic

snailbox stores Messages and lets them be created, listed, shown, their Deliveries listed and
marked Read, Archived or Unread, and nothing more, so that it stays small enough to run with no
daemon and no configuration. With a folder as its Store location it needs no network access;
with a server's address it opens one connection, to that server (ADR 0003). Identity,
authentication, Connectors and the server that keeps a Store for other machines are separate
tools built on top of it, using the same commands an agent or a person uses.

## Consequences

- **A Sender is whatever name the creator declares.** snailbox does not register names or
  check that a Sender is who it claims to be. This is sound only while one operator owns
  everything writing to the Store; a setting with mutually distrusting parties needs an
  identity tool in front of snailbox, not a change to it.
- **The Receiver who lists or marks Deliveries is declared the same way.** `inbox list`,
  `read`, `archive` and `unread` take `--as <name>`, which snailbox does not verify, like a
  Sender: anyone who can run the command can list or mark any Receiver's Deliveries.
- **snailbox holds no credentials and connects to nothing but its Store.** The only
  connection a command opens is to the server its Store location names, and only when that
  location is an address (ADR 0003). Bringing Messages in from outside services, and sending
  Replies back out, belongs to the Connectors tool.
- A feature request that needs snailbox to know who someone is, or to talk to another
  service, is a request for one of those other tools.
