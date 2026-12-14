use super::upload::{reclaim, shared_kept, shared_usable};
use super::{Takes, shown_from_gpu};
use crate::hw::Kind;

#[test]
fn a_busy_picture_buffer_stays_when_the_next_picture_is_larger() {
    assert!(shared_kept(1_000, 4_000, false));
}

#[test]
fn a_free_picture_buffer_that_is_too_small_is_dropped() {
    assert!(!shared_kept(1_000, 4_000, true));
}

#[test]
fn a_free_picture_buffer_that_is_too_small_is_not_reused() {
    assert!(!shared_usable(1_000, 4_000, true));
}

#[test]
fn planes_left_out_of_the_display_are_reclaimed() {
    let mut left = vec!["y", "uv"];
    let mut freed = Vec::new();
    reclaim(&mut left, |plane| freed.push(plane));
    assert_eq!(freed, ["y", "uv"]);
    assert!(left.is_empty());
}

#[test]
fn a_display_on_cudas_gpu_shows_vulkans_pictures_from_gpu_memory() {
    let takes = Takes {
        shares: true,
        wide: true,
        on_cudas_gpu: true,
        ..Takes::default()
    };
    assert_eq!(shown_from_gpu(&takes), [Kind::Nvdec, Kind::Vulkan]);
}

#[test]
fn a_display_on_another_gpu_than_cudas_doesnt_take_vulkans_pictures() {
    let takes = Takes {
        shares: true,
        wide: true,
        on_cudas_gpu: false,
        ..Takes::default()
    };
    assert!(!shown_from_gpu(&takes).contains(&Kind::Vulkan));
}
