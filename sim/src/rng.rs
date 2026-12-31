//! The match's only source of randomness: SplitMix64, seeded by the host. Drawn from it are
//! how far shots miss their direction, and where players spawn on a map with sides. Bots
//! have generators of their own.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rng(pub u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mixed = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    /// Uniform in `0.0..1.0`, in steps of 2^-24, which `f32` holds exactly.
    pub fn unit(&mut self) -> f32 {
        const STEPS: f32 = (1u32 << 24) as f32;
        (self.next() >> 40) as f32 / STEPS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_splitmix64_reference() {
        let mut rng = Rng(1_234_567);
        let values = [(); 3].map(|()| rng.next());
        assert_eq!(
            values,
            [
                6_457_827_717_110_365_317,
                3_203_168_211_198_807_973,
                9_817_491_932_198_370_423,
            ]
        );
    }

    #[test]
    fn unit_covers_the_half_open_interval_evenly() {
        let mut rng = Rng(7);
        let mut buckets = [0; 10];
        for _ in 0..10_000 {
            let value = rng.unit();
            assert!((0.0..1.0).contains(&value));
            buckets[(value * 10.0) as usize] += 1;
        }
        assert!(buckets.iter().all(|count| (850..1150).contains(count)));
    }
}
