def park_release:
  length == 1 and (.[0] |
    type == "object" and
    all(.version, .revision, .target; type == "string" and length > 0) and
    (.target | endswith("-linux-gnu")) and
    .optimized == true and
    .features == {ui: true, instinct: true, park: true});
