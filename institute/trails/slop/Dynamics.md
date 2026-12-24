# Card physics

- [ ] Measure the first 1.5 seconds of a 2,000-card drop across five seeds in each test room. Compare a coarser collision mesh, fewer solver substeps during landing and staggered release. Check late physics ticks, wall crossings and time to rest.
- [ ] Bring the first appearance of a 1,000-card graph within 70 ms. Measure settling again after expanding a card in the middle of the graph.
- [ ] Prevent a card trapped between a dragged card and a pinned one from accumulating an impulse that throws it on release.
- [ ] Resolve the ignored Rapier graph batch test. Verify that resting cards can stay asleep while a growing card or a slow push still wakes the neighbors it reaches.
