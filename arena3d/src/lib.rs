//! CPG Arena in 3D: the creatures of the 2D arena given depth, legs on both
//! sides and joints that turn every way, in rapier3d.
//!
//! - [`creature3`]: the 3D creature file (a 2D creature file loads as it is)
//! - [`plan`]: what the physics builds, from segments or from a URDF robot
//! - [`urdf`]: URDF robots in, and creatures out as URDF
//! - [`cpg3`]: the CPG, coupled along the body: limbs, mirror pairs, neighbours
//! - [`sim3`]: the 3D physics and a race
//! - [`train`]: a small genetic algorithm to make a creature move

pub mod cpg3;
pub mod creature3;
pub mod environment;
pub mod plan;
pub mod sim3;
pub mod train;
pub mod urdf;
