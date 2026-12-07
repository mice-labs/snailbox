---
status: accepted
---

# One Store, reached over gRPC from other machines

Agents on different machines exchange Messages through one authoritative Store. A command
finds it through its Store location, the `SNAILBOX_STORE` variable: a folder path opens the
SQLite Store on that machine, and an `http://` or `https://` address reaches a server that
keeps the Store, over gRPC (an `https://` address over TLS, verifying the server's certificate
against the webpki roots only: a server whose certificate none of them signs, self-signed or
from a private CA, cannot be reached, and no setting adds a CA). Both are implementations of
one `Store` trait, so every command behaves the same against either. The server is a separate
tool, `snailbox-server`; this repo holds the trait, the SQLite Store, the gRPC client and the
`.proto` contract (`snailbox.v1`) that both sides build from.

Creating a Message takes an Idempotency key, so that a `create` whose answer was lost can be
repeated without storing the Message twice. The Store still generates the Message id
(ADR 0001).

## Considered options

- **A Store on each machine, kept in step by a sync tool.** Each machine would work offline
  and snailbox would open no connection. Rejected for now because each Store has its own
  sequence numbers (ADR 0001), so a Cursor would mean something only on the machine that
  produced it, and two machines marking the same Delivery would need a merge rule. Agents
  coordinating across machines gain more from one shared order and one Delivery state than
  from working offline. ADR 0001's random ids leave this open as a later addition.
- **HTTP with JSON bodies.** One dependency and no code generation, against gRPC's `tonic`,
  `prost` and `tokio` and a generated contract. Rejected because a server stream for waiting
  on new Messages, and clients generated for other languages, are hard to add to a
  hand-written HTTP contract once a server depends on it.
- **Message ids chosen by the creator, as email's `Message-ID` is.** A repeated `create`
  would be recognised by its id with no separate key. Rejected because commands accept any
  unique id prefix: a creator choosing ids could crowd another Message's prefix, and an id
  doubling as the repeat check lets a reused id pass for a repeat. The key is compared only
  with other keys and names no Message in any other command.

## Consequences

- **A command given a server address needs the network.** It sends a call again when no
  answer arrives (any transport failure before the server answers, such as a refused, reset or
  dropped connection or a failed TLS handshake, or an attempt's deadline passed; on tonic 0.14 an
  error tonic does not recognise counts as a transport failure too, since tonic gives it a source)
  and when the
  answer is an `UNAVAILABLE` status, whether the server or a proxy or load balancer before it
  sent that status, as gRPC's retry design (gRFC A6) reads that code; every other status
  the server answers with ends the call. It waits a growing delay with a random part before
  each attempt, from the `backon` crate, and stops about 30 seconds after the first attempt
  began, the time a command given a folder waits for SQLite's write lock, cutting short an
  attempt or a wait still running then. It keeps nothing on disk to send later.
- **A `create` that ends without an answer, with `UNAVAILABLE` each time, or with an answer it
  cannot decode, cannot tell whether the Message was stored.** A proxy may have forwarded it
  before answering `UNAVAILABLE`, and the server may have stored it before sending an answer
  the client cannot read. It says so and prints the Idempotency key it used, which each retry sent
  again; running it again with `--key` stores the Message at most once. Run again without
  `--key`, it uses a new key and can store the Message a second time.
- **The client sends no credentials.** Who may reach the server is left to the network it
  listens on, such as a private overlay network. Senders and Receivers remain declared and
  unverified (ADR 0002), now by anyone who can reach the server.
- **snailbox becomes a library with a caller outside its repo.** A change to the trait or
  to `snailbox.v1` can break `snailbox-server`.
- The gRPC client owns an async runtime that drives each call to its answer, so the `Store`
  trait stays synchronous for the SQLite Store and for commands.
