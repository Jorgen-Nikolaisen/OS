//! Nice values and weights (given).
//!
//! A nice value runs from -20 (most favoured) to 19 (least favoured).
//! Proportional-share policies turn it into a *weight*, using the same table
//! as Linux: each nice step is worth about 25% more or less CPU, and nice 0
//! has weight 1024.

/// Weight of a nice-0 thread.
pub const NICE_0_WEIGHT: u64 = 1024;

const PRIO_TO_WEIGHT: [u64; 40] = [
    /* -20 */ 88761, 71755, 56483, 46273, 36291,
    /* -15 */ 29154, 23254, 18705, 14949, 11916,
    /* -10 */ 9548, 7620, 6100, 4904, 3906,
    /*  -5 */ 3121, 2501, 1991, 1586, 1277,
    /*   0 */ 1024, 820, 655, 526, 423,
    /*   5 */ 335, 272, 215, 172, 137,
    /*  10 */ 110, 87, 70, 56, 45,
    /*  15 */ 36, 29, 23, 18, 15,
];

/// Weight for a nice value (clamped to -20..=19).
pub fn weight(nice: i32) -> u64 {
    PRIO_TO_WEIGHT[(nice.clamp(-20, 19) + 20) as usize]
}

/// Lottery tickets for a nice value (the same as its weight).
pub fn tickets(nice: i32) -> u64 {
    weight(nice)
}
