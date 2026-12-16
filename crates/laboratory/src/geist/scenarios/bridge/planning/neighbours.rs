//! All decision state is local to one stone. The facilitator knows the
//! bank geometry, which radios can reach each other and the delivery clock.
use super::{
    Brief, Claim, EPS, LAST_SIGNAL_TICK, MAX_CONTACTS, Offer, RADIUS_M, Stream, Survey, cover,
    distance,
};
use std::collections::BTreeMap;

struct Agent {
    own: Option<Offer>,
    widths: BTreeMap<u64, f64>,
}

impl Agent {
    fn new(own: Option<Offer>) -> Self {
        let mut widths = BTreeMap::new();
        if let Some(o) = own {
            widths.insert(o.stone.id, o.width_m);
        }
        Self { own, widths }
    }

    fn beacon(&self, sender: u64) -> [u8; 16] {
        let width = self.own.map_or(0., |o| o.width_m);
        let mut payload = [0u8; 16];
        payload[..8].copy_from_slice(&sender.to_le_bytes());
        payload[8..].copy_from_slice(&width.to_le_bytes());
        payload
    }

    fn receive(&mut self, payload: [u8; 16]) {
        let id = u64::from_le_bytes(payload[..8].try_into().expect("message header"));
        let width = f64::from_le_bytes(payload[8..].try_into().expect("message body"));
        if self.own.is_some() && width > 0. {
            self.widths.insert(id, width);
        }
    }

    fn covered(&self, brief: Brief) -> bool {
        self.widths.values().sum::<f64>() + EPS >= brief.cover_m
    }

    fn decide(self, brief: Brief) -> Option<Claim> {
        let offer = self.own?;
        let mut widths: Vec<_> = self.widths.into_iter().collect();
        widths.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        let (count, reserve) = cover(widths.iter().map(|p| p.1), brief.cover_m);
        let team = &widths[..count];
        let i = team.iter().position(|p| p.0 == offer.stone.id)?;
        let left: f64 = team[..i].iter().map(|p| p.1).sum();
        let right = team[i + 1..].iter().rev().map(|p| p.1).sum::<f64>() + reserve;
        Some(offer.claim((left - right) * 0.5))
    }
}

struct Message {
    due: u16,
    recipient: u64,
    payload: [u8; 16],
}

/// The four nearest contacts must agree on the link. A popular transmitter
/// cannot acquire an unbounded number of listeners by being on their lists.
fn contacts(stream: &Stream) -> BTreeMap<u64, Vec<u64>> {
    let mut neighbors = BTreeMap::new();
    for s in &stream.stones {
        let mut nearest: Vec<_> = stream
            .stones
            .iter()
            .filter(|t| t.id != s.id)
            .map(|t| (distance(s.initial, t.initial), t.id))
            .filter(|(d, _)| *d <= RADIUS_M)
            .collect();
        nearest.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let ids: Vec<_> = nearest
            .into_iter()
            .take(MAX_CONTACTS)
            .map(|p| p.1)
            .collect();
        neighbors.insert(s.id, ids);
    }
    let proposed = neighbors.clone();
    for (&id, peers) in &mut neighbors {
        peers.retain(|other| proposed[other].contains(&id));
    }
    neighbors
}

pub(super) fn coordinate(
    stream: &Stream,
    brief: Brief,
    delay: u8,
    drop: Option<u64>,
) -> (Vec<Claim>, u64, u64, u16) {
    let neighbors = contacts(stream);
    let mut actors = BTreeMap::new();
    for &s in &stream.stones {
        let local = Survey::at(stream, s);
        actors.insert(s.id, Agent::new(Offer::survey(s, local, brief)));
    }

    let mut mail: Vec<Message> = Vec::new();
    let mut messages = 0;
    let mut lost = 0;
    for tick in 0..=LAST_SIGNAL_TICK {
        for m in mail.iter().filter(|m| m.due == tick) {
            actors
                .get_mut(&m.recipient)
                .expect("channel exists")
                .receive(m.payload);
        }
        if tick == LAST_SIGNAL_TICK || actors.values().all(|a| a.own.is_none() || a.covered(brief))
        {
            let claims = actors
                .into_values()
                .filter_map(|a| a.decide(brief))
                .collect();
            return (claims, messages, lost, tick);
        }
        for (&recipient, peers) in &neighbors {
            if actors[&recipient].covered(brief) {
                continue;
            }
            for &sender in peers {
                messages += 1;
                if drop == Some(sender) {
                    lost += 1;
                    continue;
                }
                mail.push(Message {
                    due: tick + 1 + u16::from(delay),
                    recipient,
                    payload: actors[&sender].beacon(sender),
                });
            }
        }
    }
    unreachable!("bounded controller always returns at the final tick")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutual_radios_use_distance_then_id_and_wait_for_actual_delivery() {
        let mut stream = Stream::default();
        stream.stones.truncate(7);
        // Five simultaneous contacts exactly 2.5 m from the first radio,
        // then an isolated transmitter. No tie depends on vector order.
        for (s, point) in stream.stones.iter_mut().zip([
            [-8., 0.],
            [-5.5, 0.],
            [-10.5, 0.],
            [-8., 2.5],
            [-8., -2.5],
            [-6.5, 2.],
            [-20., 0.],
        ]) {
            s.initial = point;
        }
        let links = contacts(&stream);
        assert_eq!(links[&1], [2, 3, 4, 5]);
        assert!(!links[&6].contains(&1));
        assert!(links[&7].is_empty());
        for (&id, peers) in &links {
            assert!(peers.len() <= 4);
            for &other in peers {
                assert!(links[&other].contains(&id));
                assert!(
                    distance(
                        stream.stones[id as usize - 1].initial,
                        stream.stones[other as usize - 1].initial
                    ) <= 3.
                );
            }
        }
        stream.stones.reverse();
        assert_eq!(contacts(&stream), links);

        let mut stream = Stream::default();
        stream.stones.truncate(3);
        let brief = Brief::new(&stream, &[0., 0.15]).unwrap();
        let (_, messages, lost, ticks) = coordinate(&stream, brief, 0, None);
        assert_eq!((messages, lost, ticks), (6, 0, 1));
        let (_, messages, lost, ticks) = coordinate(&stream, brief, 2, None);
        assert_eq!((messages, lost, ticks), (18, 0, 3));
        // Duplicated widths from two senders cannot fill three slots.
        let (_, messages, lost, ticks) = coordinate(&stream, brief, 0, Some(1));
        assert_eq!((messages, lost, ticks), (34, 16, 8));
        // Delivery at tick 9 is beyond the horizon. Three independent
        // partial proposals compete for one place, even though all sent.
        let (claims, messages, lost, ticks) = coordinate(&stream, brief, 8, None);
        assert_eq!((messages, lost, ticks), (48, 0, 8));
        assert_eq!(claims.len(), 3);
        assert!(claims.iter().all(|c| c.centre == claims[0].centre));
    }
}
