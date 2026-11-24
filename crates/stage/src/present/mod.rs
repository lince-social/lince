//! Per-output presentation (design: `04c` C10): the frame clock, the lead estimator, the GPU
//! queue model, the governor for flat frames and the sampling of dynamics snapshots.

pub mod clock;
pub mod governor;
pub mod sampling;
