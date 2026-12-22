//! What the menu shows and where: its sections, the lists some of them open
//! and the order in each. An option of the settings file is named by its key.

use super::Control;

pub(super) enum Item {
    Opt(&'static str),
    /// Belongs to the switch above it, shown while that is on.
    Child(&'static str, &'static str),
    Control(Control),
    Group(&'static Group),
    /// Every key that can be changed, and the way back to the first ones.
    Keys,
}

pub(super) struct Group {
    pub(super) name: &'static str,
    pub(super) items: &'static [Item],
}

pub(super) struct Page {
    pub(super) name: &'static str,
    pub(super) items: &'static [Item],
}

use Item::{Child, Group as Open, Keys, Opt};

const fn control(c: Control) -> Item {
    Item::Control(c)
}

/// The section of the keyboard and mouse, and the engine's own settings.
pub(super) const KEYBOARD: usize = 4;
pub(super) const ENGINE: usize = 5;

pub(super) const PAGES: [Page; 6] = [
    Page {
        name: "tab.performance",
        items: &[
            Opt("frame_rate"),
            Opt("upscaler"),
            Opt("upscaler_mode"),
            Opt("upscaler_sharpening"),
            Opt("upscaler_sharpener"),
            Opt("ray_reconstruction"),
            Opt("frame_generation"),
            Opt("reflex"),
            Opt("texture_detail"),
            Opt("draw_scale"),
            Opt("crowd_density"),
            Opt("traffic_density"),
        ],
    },
    Page {
        name: "tab.picture",
        items: &[
            Opt("display_mode"),
            Opt("gamma"),
            Opt("motion_blur"),
            Child("motion_blur_scale", "motion_blur"),
            Opt("depth_of_field"),
            Opt("vignette"),
            Opt("aim_vignette"),
            Opt("dark_edges"),
            Opt("heat_haze"),
            Opt("hdr"),
            Child("hdr_paper_white", "hdr"),
            Child("hdr_peak_nits", "hdr"),
        ],
    },
    Page {
        name: "tab.camera",
        items: &[
            Opt("first_person"),
            Opt("fov_third_on_foot"),
            Opt("fov_third_vehicle"),
            Opt("fov_first_on_foot"),
            Opt("fov_first_vehicle"),
        ],
    },
    Page {
        name: "tab.controller",
        items: &[
            Opt("left_stick_sensitivity"),
            Opt("left_stick_curve"),
            Opt("right_stick_sensitivity"),
            Opt("right_stick_curve"),
            control(Control::Prompts),
        ],
    },
    Page {
        name: "tab.keyboard",
        items: &[
            control(Control::AimSensitivity),
            control(Control::StickSensitivity),
            control(Control::InvertY),
            control(Control::KeyboardDriving),
            control(Control::VehicleAutoCenter),
            control(Control::WheelWeaponSwitch),
            Open(&Group { name: "keys", items: &[Keys] }),
            control(Control::SprintMode),
            control(Control::NativeActions),
            control(Control::AutoPadLayout),
        ],
    },
    Page {
        name: "tab.engine",
        items: &[
            Open(&Group {
                name: "shadows",
                items: &[
                    Opt("directional_shadow_quality"),
                    Opt("local_shadow_quality"),
                    Opt("shadow_soft_shadows"),
                    Opt("shadow_long_shadows"),
                    Opt("shadow_grass_shadows"),
                    Opt("shadow_particle_shadows"),
                    Opt("shadow_alpha_shadow_quality"),
                    Opt("shadow_alpha_tinted_shadows"),
                    Opt("directional_screen_space_shadow_quality"),
                    Opt("world_height_shadow_quality"),
                    Opt("rt_directional_shadows"),
                    Opt("rt_local_shadows"),
                    Opt("rt_lod_light_shadows"),
                    Opt("rt_dynamic_shadows"),
                ],
            }),
            Open(&Group {
                name: "light",
                items: &[
                    Opt("lighting_quality"),
                    Opt("global_illumination_quality"),
                    Opt("reflection_quality"),
                    Opt("mirror_quality"),
                    Opt("ssro_sample_count"),
                    Opt("volumetrics_quality"),
                    Opt("volumetrics_lighting_quality"),
                    Opt("volumetrics_raymarch_resolution_unclamped"),
                    Opt("lens_flares_screen_res_div_exponent"),
                    Opt("alpha_transmission"),
                    Opt("timecycle_quality"),
                    Opt("bvh_quality"),
                ],
            }),
            Open(&Group {
                name: "water",
                items: &[
                    Opt("water_quality"),
                    Opt("water_lighting_quality"),
                    Opt("water_simulation_quality"),
                    Opt("water_surface_wave_sim_quality"),
                    Opt("water_tessellation_quality"),
                    Opt("water_reflection_ssr"),
                    Opt("water_reflection_res_x"),
                    Opt("water_reflection_res_y"),
                ],
            }),
            Open(&Group {
                name: "textures",
                items: &[
                    Opt("texture_quality"),
                    Opt("texture_streaming_quality"),
                    Opt("max_tex_upgrades_per_frame"),
                    Opt("ped_max_texture_quality"),
                    Opt("ped_prop_max_texture_quality"),
                    Opt("vehicle_max_texture_quality"),
                    Opt("weapon_max_texture_quality"),
                    Opt("manual_mip_bias"),
                    Opt("tex_lod_scale_global"),
                    Opt("tex_lod_scale_mat_high"),
                    Opt("tex_lod_scale_mat_med"),
                    Opt("tex_lod_scale_mat_low"),
                    Opt("tex_lod_scale_buildings"),
                    Opt("tex_lod_scale_objects"),
                    Opt("tex_lod_scale_hd"),
                    Opt("tex_lod_scale_orphan_hd"),
                    Opt("tex_lod_scale_lod"),
                    Opt("tex_lod_scale_slod1"),
                    Opt("tex_lod_scale_slod2"),
                    Opt("tex_lod_scale_slod3"),
                    Opt("tex_lod_scale_slod4"),
                ],
            }),
            Open(&Group {
                name: "people",
                items: &[
                    Opt("hair_simulation_quality"),
                    Opt("hair_gpu_memory_budget"),
                    Opt("fur_display_quality"),
                    Opt("subsurface_scatter_quality"),
                    Opt("vehicle_hd_count"),
                    Opt("vehicle_lod_bias"),
                    Opt("damage_models_enabled"),
                ],
            }),
            Open(&Group {
                name: "scenery",
                items: &[
                    Opt("tree_quality"),
                    Opt("tree_tessellation_enabled"),
                    Opt("grass_lod"),
                    Opt("lod_scale"),
                    Opt("small_cull_threshold"),
                    Opt("imposter_quality"),
                    Opt("tessellation"),
                    Opt("pom_quality"),
                    Opt("deepsurface_quality"),
                    Opt("decal_quality"),
                    Opt("decoration_resolution_shift"),
                    Opt("particle_quality"),
                ],
            }),
            Open(&Group {
                name: "engine",
                items: &[
                    Opt("frame_generator"),
                    Opt("taa"),
                    Opt("panel_scale"),
                    Opt("first_person_fov"),
                    Opt("scaling_mode"),
                    Opt("sharpen_intensity"),
                    Opt("motion_blur_limit"),
                    Opt("sync_interval"),
                    Opt("desired_fps"),
                    Opt("graphics_quality_preset"),
                    Opt("vrs_enabled"),
                    Opt("map_msaa"),
                    Opt("async_compute_enabled"),
                    Opt("transfer_queues_enabled"),
                ],
            }),
        ],
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::menu::{lang, mnk};
    use larp_game::settings::{Page as Section, SETTINGS};

    fn walk(items: &'static [Item], see: &mut impl FnMut(&'static Item)) {
        for item in items {
            see(item);
            if let Open(group) = item {
                walk(group.items, see);
            }
        }
    }

    #[test]
    fn every_option_has_one_place_and_every_row_its_words() {
        let mut keys = Vec::new();
        for page in &PAGES {
            assert!(lang::get(page.name).is_some(), "{}", page.name);
            walk(page.items, &mut |item| match item {
                Opt(key) | Child(key, _) => keys.push(*key),
                Item::Control(c) => {
                    for part in ["name", "text"] {
                        assert!(lang::get(&format!("{part}.{}", c.key())).is_some(), "{part}.{}", c.key());
                    }
                }
                Open(group) => {
                    for part in ["name", "text"] {
                        assert!(lang::get(&format!("{part}.group.{}", group.name)).is_some(), "{}", group.name);
                    }
                }
                Keys => {}
            });
        }
        for def in SETTINGS {
            let shown = usize::from(!def.at_launch() && !def.ini_only());
            assert_eq!(keys.iter().filter(|k| **k == def.key).count(), shown, "{}", def.key);
            if shown == 1 {
                assert!(lang::get(&format!("name.{}", def.key)).is_some(), "{}", def.key);
                let own = lang::get(&format!("text.{}", def.key)).is_some();
                assert!(own || def.page == Section::Untested, "{}", def.key);
            }
        }
        assert!(keys.iter().all(|k| SETTINGS.iter().any(|d| d.key == *k)));
        for bind in mnk::CONTROLS {
            for part in ["name", "text"] {
                assert!(lang::get(&format!("{part}.bind.{}", bind.key)).is_some(), "{}", bind.key);
            }
        }
    }
}
