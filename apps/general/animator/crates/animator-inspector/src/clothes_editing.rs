use animator_wardrobe::Closed;
use rikka_model::Fabric;
use rikka_physics_tailor::Strength;

pub trait ClothesEditing {
    fn unfold_garment(&mut self, garment: &str);
    fn unfold_fastener(&mut self, fastener: &str);
    fn set_fabric(&mut self, garment: &str, fabric: Option<Fabric>);
    fn close_fastener(&mut self, fastener: &str, closed: Closed);
    fn toggle_fastener_key(&mut self, fastener: &str);
    fn set_fastener_strength(&mut self, fastener: &str, strength: Strength);
    fn set_fastener_place(&mut self, fastener: &str, place: f32);
}
