# Lingua

`.lingua` files under `institute/trails/` contain **Records**, which hold the
owner's documentation, declarations, and task plan in one format. Lince's
main Record is `institute/trails/Lince.lingua`, with related Records under
`institute/trails/`. Instinct ingests selected Records, so they are read
by people who were not in your conversation.

## Read them. The owner writes them.

Read any `.lingua` freely, quote it, plan from it, reconcile against it.

When you have text that belongs in a Record, put it in chat or in the adjacent
`.md` and the owner pastes it. The editing stays theirs — a Record half in
their voice and half in yours is one nobody can trust.

This holds for prose, a heading, a typo, a checkbox, a `quantity`, everything:
never write into a `.lingua`. The one exception is the owner asking for that
exact edit in that exact file.

Your own writing goes in `<Same-Name>.md`, beside the `.lingua` it belongs to.
Create them whenever you want one. Nothing ingests them.

## Precedence

Where `<Subject>.lingua` and `<Subject>.md` both exist, the
Record is the higher source of truth and the Markdown holds agent reasoning.
Reconcile the Markdown to the Record. If they conflict, keep the Record's
decision and say out loud that the Markdown disagrees.

## Reading a Record

```
Lince, the tool (@tool: 1 @apple, is #chapter, #instinct, #part-of @first-steps, #done) { r_YJQ...
Free description text: Markdown, mermaid, whatever the owner wrote.
} r_YJQ...
```

- **Title** — everything before `(`.
- **`@tool:`** — the slug, the short name other Records reference as `@tool`.
  A Record may be anonymous, and then the header opens straight at its quantity.
- **`1 @apple`** — the quantity and its optional unit, itself a Record's slug.
  Negative is a Need, positive a Contribution, zero neither.
- **`is #chapter`** — an identity field: what this Record *is*.
- **`#instinct`, `#done`** — assertions: tags the owner applied.
- **`#part-of @first-steps`** — an assertion linking to another Record. An
  assertion may also carry an amount, as `#needs: 3 @apple`.
- **`r_YJQ...`** — the durable uid, written back into the file by the tooling.
  It is authoritative; the title is decoration.
- **`[[Title|uid]]`** in body text — a link to another Record, resolved by uid.

A file with no metadata block is adopted: derived uid, filed under the root.
That is normal, not a defect.

## Authority

`crates/lingua/src/grammar.rs` is the syntax authority. The parser, formatter,
and checker share this typed `rust-sitter` grammar. See the Lingua Record in
`institute/trails/Lince.lingua` and the examples in
`institute/trails/techne/hephaestus/computer-science/programming-languages-and-implementation/lingua/`.

To sync a script, give its Record the identity `is #command` and put the
source in a single fenced `lingua` block. Sync stores the source and its
language without executing it or importing declarations inside the block.
Export preserves the Record's identity. When `is #command` is absent, a
Lingua Command uses a `lingua-command` fence, even if it has no identity.
In those Records an ordinary `lingua` example remains documentation.
Use `lince lingua FILE` to run a file containing one such Command. In Lince,
open the Command and choose Run to read the active instance. The script's
`dir` setting only affects the CLI.

New Commands default to Bash on Unix. Select Lingua to change the interpreter
without converting the source. Synced scripts keep their declared language.
Code editor is optional in Command and in the editable description of a
Command Record. Both editors share the Record's changes and undo history.

In the code editor or a `.lingua` IDE tab, type `@` for Records or `#` for
concepts from the open database. Names in scope and built-in functions
appear as you type. Ctrl+Space also requests suggestions. Ctrl+click an
`@reference` to open its Record. Hover over a highlighted line for the
first syntax or binding error. Checking code never runs the script.

## Commands

```
cargo run -p lingua -- check
cargo run -p lingua -- fmt
```

Both commands default to `institute/trails/Lince.lingua` and accept an
explicit file or directory. `check` parses the input and counts Records,
Frequencies, and Rules. `fmt` reports files that need formatting.
`fmt --write` rewrites the owner's files, so leave it to the owner.
