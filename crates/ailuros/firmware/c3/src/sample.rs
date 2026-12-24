pub fn sample(sequence: u16, counts: u16) -> Option<[u8; 4]> {
    if counts > 4095 {
        return None;
    }
    let [s0, s1] = sequence.to_le_bytes();
    let [c0, c1] = counts.to_le_bytes();
    Some([s0, s1, c0, c1])
}

#[cfg(test)]
mod tests {
    use super::sample;

    #[test]
    fn sample_boundaries() {
        assert_eq!(sample(0, 0), Some([0, 0, 0, 0]));
        assert_eq!(sample(0x1234, 4095), Some([0x34, 0x12, 0xff, 0x0f]));
        assert_eq!(sample(1, 4096), None);
    }
}
