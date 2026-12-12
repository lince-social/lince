# Cell radio notes

A pair of Lince Cells can exchange short notes through two configured Meshtastic
radios without an internet connection. Each radio needs the same primary channel
and compatible radio settings. Configure the correct region and airtime limits
on the radios before use. Give the serial connection to one client at a time.

## Pair

On each computer, use the data directory of an existing Cell. The command reads
the Cell's operational key locally. The signed card it prints contains only
public keys and a signature.

```sh
lince radio --data "$CELL" identity
```

Exchange the two cards in person or through a trusted channel. Verify the entire
card and the remote radio's eight-digit hexadecimal node ID. A signature proves
control of the key. The person pairing the two Cells decides who owns it.

```sh
lince radio --data "$CELL" pair ana '!a1234567' "$ANA_CARD"
```

Repeat on the other computer with your own card and radio ID. To change a peer,
first run `forget NAME`. Forgetting removes its pending and received notes and
receipts. A radio pairing is independent of Organ membership. Revoke a pairing
explicitly if a device or key is lost.

## Exchange

```sh
printf '%s' 'Meet near the library' | lince radio --data "$CELL" send ana
lince radio --data "$CELL" status
lince radio --data "$CELL" sync /dev/ttyACM0 300
lince radio --data "$CELL" inbox
```

Run sync on both ends during overlapping intervals. A note can contain up to
140 UTF-8 bytes. Each pending note remains sealed until the receiver writes it
to disk and returns an authenticated receipt, or the 24-hour window ends.
A receipt confirms storage. The recipient may read the note later. The two
system clocks should agree within five minutes.

When a connection drops, reconnect the radio and run sync again. The sender
retries with increasing delays from 30 seconds to an hour. A repeated note
returns another receipt without creating a second inbox entry. Use `cancel ID`
to stop further attempts. A copy already transmitted can still arrive.

## Limits

This transport is for notes only. Pairing grants no Record access. Each Cell
supports 32 peers, 256 pending notes and 256 retained notes. Incoming notes
expire 24 hours after their send time. Keep the original Cell key available
throughout that window. The local mail file stores encrypted payloads alongside
peer names, delivery times and IDs. The radio network can see addressing and
traffic patterns. This version uses long-lived paired keys and provides no
forward secrecy after key compromise.

The [Meshtastic client protocol](https://meshtastic.org/docs/development/device/client-api/)
carries these messages on PRIVATE_APP with a three-hop limit. The adapter
does not change radio settings. The standalone `lince-radio` command accepts
the same arguments and requires an explicit `--data` directory.

## Offline validation

Run `python3 crates/radio/tests/serial.py /path/to/lince` with a downloaded
Linux application or the standalone `lince-radio` executable. This creates two
temporary identities and two local pseudoterminals. It never opens a physical
radio or uses the owner's Cell.
