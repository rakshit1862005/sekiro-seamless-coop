//! Cosmetic settings for native remote Wolves. Only the game thread edits material rows.
use std::collections::HashSet;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

use fromsoftware_shared::FromStatic;
use sekiro::param::{NPC_PARAM_ST, PHANTOM_PARAM_ST as Material, ParamDef, ROLE_PARAM_ST, SP_EFFECT_VFX_PARAM_ST};
use sekiro::sprj::SoloParamRepository;

use crate::peers::{MAX_PLAYERS, PeerId};

const COLORS: [[u8; 3]; MAX_PLAYERS] = [
    [255, 192, 87], [70, 222, 211], [255, 128, 111],
    [180, 153, 255], [153, 220, 105], [113, 178, 255],
];
// Legacy multiplayer and test effects. Exclude any used by NPCs, roles or VFX
// in the user's actual game data. Never take a story apparition or remnant row.
const CANDIDATES: &[u32] = &[
    35, 36, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114,
    115, 116, 117, 118, 119, 120, 121, 122, 123, 124, 125, 126, 127, 128, 129, 130,
    65, 66, 67, 68, 69, 70, 71, 72, 73, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91,
];
static MATERIAL_IDS: [AtomicI32; MAX_PLAYERS] = [const { AtomicI32::new(-1) }; MAX_PLAYERS];

pub fn hud_color(id: PeerId, alpha: f32) -> [f32; 4] {
    let [r, g, b] = COLORS.get(id.index()).copied().unwrap_or([235; 3]);
    [r as f32 / 255., g as f32 / 255., b as f32 / 255., alpha]
}

pub fn material_id(id: PeerId) -> Option<i32> {
    let row = MATERIAL_IDS.get(id.index())?.load(Ordering::Acquire);
    (row >= 0).then_some(row)
}

fn outfit_material(original: &Material, [r, g, b]: [u8; 3], strength: u8) -> Material {
    let mut m = original.clone();
    let rim = f32::from(strength.min(100)) / 100.0;
    m.set_alpha(1.0);
    m.set_blend_rate(rim);
    m.set_blend_type(0);
    m.set_is_no2_pass(1);
    m.set_is_edge_subtract(0);
    m.set_is_front_subtract(0);
    m.set_front_color_a(0.0);
    m.set_light_color_a(0.0);
    m.set_diff_mul_color_a(1.0);
    m.set_spec_mul_color_a(1.0);
    m.set_diff_mul_color_r(255);
    m.set_diff_mul_color_g(255);
    m.set_diff_mul_color_b(255);
    m.set_spec_mul_color_r(255);
    m.set_spec_mul_color_g(255);
    m.set_spec_mul_color_b(255);
    m.set_edge_color_a(rim);
    m.set_edge_color_r(r);
    m.set_edge_color_g(g);
    m.set_edge_color_b(b);
    m
}

fn select_rows(repo: &SoloParamRepository) -> Option<[Option<u32>; MAX_PLAYERS]> {
    let file = |name: &str| repo.params().find(|p| p.struct_name() == name);
    let mut used = HashSet::new();
    // Each lookup verifies the struct name before using the SDK's typed iterator.
    for (_, n) in unsafe { file(NPC_PARAM_ST::NAME)?.data.rows::<NPC_PARAM_ST>() } {
        used.extend([n.phantom_shader_id(), n.wander_ghost_phantom_id()]);
    }
    for (_, v) in unsafe { file(SP_EFFECT_VFX_PARAM_ST::NAME)?.data.rows::<SP_EFFECT_VFX_PARAM_ST>() } {
        used.insert(v.phantom_param_overwrite_id());
    }
    for (_, role) in unsafe { file(ROLE_PARAM_ST::NAME)?.data.rows::<ROLE_PARAM_ST>() } {
        used.extend([role.phantom_param_id(), role.phantom_param_id_vow_rank1(),
            role.phantom_param_id_vow_rank2(), role.phantom_param_id_vow_rank3(), role.sign_phantom_id()]);
    }
    let fx = file(Material::NAME)?;
    let mut available = CANDIDATES.iter().copied().filter(|id| {
        !used.contains(&(*id as i32)) && unsafe { fx.get::<Material>(*id) }.is_some()
    });
    Some(std::array::from_fn(|_| available.next()))
}

struct Saved {
    id: u32,
    original: Material,
    written: Material,
}

#[derive(Default)]
pub struct WolfMaterials {
    table: usize,
    rows: [Option<u32>; MAX_PLAYERS],
    saved: [Option<Saved>; MAX_PLAYERS],
    previous: Option<(u8, u8)>,
    retry_at: Option<Instant>,
}

impl WolfMaterials {
    pub fn world_changed(&mut self) {
        for id in &MATERIAL_IDS { id.store(-1, Ordering::Release); }
        self.previous = None;
        self.retry_at = None;
    }

    pub fn update(&mut self, active: u8, strength: u8) {
        if self.previous == Some((active, strength)) || (active == 0 && self.saved.iter().all(Option::is_none)) {
            return;
        }
        let now = Instant::now();
        if self.retry_at.is_some_and(|at| now < at) { return; }
        self.retry_at = Some(now + Duration::from_secs(1));
        let Ok(repo) = (unsafe { SoloParamRepository::instance_mut() }) else { return };
        let Some(table) = repo.params().find(|p| p.struct_name() == Material::NAME) else { return };
        let identity = std::ptr::from_ref(&*table.data) as usize;
        if self.table != identity {
            self.world_changed();
            self.retry_at = Some(now + Duration::from_secs(1));
            self.saved = Default::default();
            let Some(rows) = select_rows(repo) else { return };
            self.rows = rows;
            self.table = identity;
            crate::log::line(&format!("appearance: available outfit rim rows by roster slot {:?}", self.rows));
        }
        let Some(table) = repo.params_mut().find(|p| p.struct_name() == Material::NAME) else { return };
        for (i, id) in self.rows.into_iter().enumerate() {
            let Some(id) = id else { continue };
            // The resource above is PHANTOM_PARAM_ST, and the SDK checks the row ID.
            let Some(row) = (unsafe { table.get_mut::<Material>(id) }) else { continue };
            MATERIAL_IDS[i].store(-1, Ordering::Release);
            if let Some(saved) = self.saved[i].take() {
                if saved.id != id || *row != saved.written {
                    // A different mod or a resource reload replaced it. Leave it alone.
                    self.rows[i] = None;
                    continue;
                }
                *row = saved.original;
            }
            if active & (1 << i) != 0 {
                let original = row.clone();
                let written = outfit_material(&original, COLORS[i], strength);
                *row = written.clone();
                self.saved[i] = Some(Saved { id, original, written });
                MATERIAL_IDS[i].store(id as i32, Ordering::Release);
                crate::log::line(&format!("appearance: slot {i} uses opaque outfit material {id}, rim {strength}%"));
            }
        }
        self.previous = Some((active, strength));
        self.retry_at = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outfit_keeps_opaque_neutral_diffuse_and_only_tints_edges() {
        let base = Material::default();
        for (i, rgb) in COLORS.iter().copied().enumerate() {
            let m = outfit_material(&base, rgb, 18);
            assert_eq!([m.edge_color_r(), m.edge_color_g(), m.edge_color_b()], rgb);
            assert_eq!([m.diff_mul_color_r(), m.diff_mul_color_g(), m.diff_mul_color_b()], [255; 3]);
            assert_eq!([m.spec_mul_color_r(), m.spec_mul_color_g(), m.spec_mul_color_b()], [255; 3]);
            assert_eq!((m.front_color_a(), m.light_color_a(), m.alpha()), (0., 0., 1.));
            assert_eq!((m.edge_color_a(), m.blend_rate()), (0.18, 0.18));
            assert_eq!(hud_color(PeerId(i as u8), 1.)[0], rgb[0] as f32 / 255.);
            assert!(!COLORS[..i].contains(&rgb));
        }
        assert_eq!(outfit_material(&base, COLORS[1], 0).edge_color_a(), 0.);
    }
}
