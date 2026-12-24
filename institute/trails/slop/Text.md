# Text and clipboard

- [ ] Publish selected text as the primary selection and paste it with the middle button. Test native fields and an external application in both directions without changing the regular clipboard.
- [ ] Make the test harness honor the MIME types in the actual paste request. Cover competing text and image offers and an unavailable type.
- [ ] Measure typing in a long single paragraph and appending to a streamed reply. Reuse unchanged lines and check wrapping and caret positions against a full layout.
- [ ] Measure producing accessible text runs from shaped words without laying out plain labels twice. Compare cluster boundaries, reading order and bounds with a screen reader attached.
