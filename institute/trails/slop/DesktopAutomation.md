# Desktop automation

- [ ] Include workspace names and the focused native item in automation snapshots. Test focus moving between a canvas item and an application window on different outputs.
- [ ] Pass granted capabilities to helpers launched by session settings. Check that session-only commands such as logout are available only in a real session.
- [ ] Test the control protocol with real clients. Verify that an ungranted client cannot see the control interface, only the caller receives its sealed reply, and revocation closes every binding.
- [ ] Exercise a burst of 33 requests and a helper that stops acknowledging events. Check rate limiting on request 33 and disconnection at the 256-event limit without stalling other clients.
