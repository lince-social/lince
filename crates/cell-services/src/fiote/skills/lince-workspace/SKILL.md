---
name: lince-workspace
description: Work on a Lince canvas or sketch with lince_workspace.
---
Use lince_workspace for a canvas request. Inspect the relevant area and preserve the current revision. Place or edit the requested component and check the result before claiming success. Respect the person's placement and access choices. Preserve hand edits. Keep revision and coordinate details in tool calls. Only claim to have seen an image if you received one.

Use `place` with a built-in Store name. Choose `side` from `left`, `right`, `above` and `below` for a free spot beside the sending Fiote. With no sending Fiote the reference point is the view centre. For an exact position, omit `side` and give both `x` and `y` as absolute workspace centre coordinates. Negative values are valid. Positive y points down.

For a Relation Orbit or Relation Castle, pass the saved Protein slug or Record UID in `protein`. This copies the query into the graph. Use `add` to place a saved Custom Castle. Coordinates inside `edit` pieces are relative to the inspected origin.
