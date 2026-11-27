use crate::panel::PanelProfile;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Filter {
    Mitchell,
    CatmullRom,
    Lanczos3,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GamutMapping {
    Nearest,
    KeepHue,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Halftone {
    FloydSteinberg,
    JarvisJudiceNinke,
    Stucki,
    Sierra,
    SierraLite,
    Atkinson,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InkChoice {
    Nearest,
    Balanced,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Precision {
    Exact,
    Table(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderOptions {
    pub filter: Filter,
    pub sharpen: f32,
    pub gamut: GamutMapping,
    pub precision: Precision,
    pub halftone: Halftone,
    pub ink_choice: InkChoice,
    pub chroma_weight: f32,
    pub error_limit: f32,
}

const COLOUR_TABLE_SIZE: usize = 17;

impl RenderOptions {
    pub fn for_profile(profile: &PanelProfile) -> Self {
        if profile.palette().len() > 4 {
            return Self::default();
        }
        Self {
            halftone: Halftone::FloydSteinberg,
            ink_choice: InkChoice::Balanced,
            ..Self::default()
        }
    }

    pub fn legacy() -> Self {
        Self {
            filter: Filter::Mitchell,
            sharpen: 0.0,
            gamut: GamutMapping::Nearest,
            precision: Precision::Exact,
            halftone: Halftone::FloydSteinberg,
            ink_choice: InkChoice::Nearest,
            chroma_weight: 2.0,
            error_limit: 0.15,
        }
    }
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            filter: Filter::Mitchell,
            sharpen: 0.0,
            gamut: GamutMapping::Nearest,
            precision: Precision::Table(COLOUR_TABLE_SIZE),
            halftone: Halftone::Stucki,
            ink_choice: InkChoice::Nearest,
            chroma_weight: 1.0,
            error_limit: 0.05,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Panel;

    #[test]
    fn small_palettes_balance_their_inks() {
        for panel in [Panel::Mono4In26, Panel::Bwry2In9] {
            let options = RenderOptions::for_profile(&panel.profile());
            assert_eq!(options.ink_choice, InkChoice::Balanced, "{panel:?}");
        }
        for panel in [Panel::Spectra6In13_3, Panel::Spectra6In7_3] {
            let options = RenderOptions::for_profile(&panel.profile());
            assert_eq!(options, RenderOptions::default(), "{panel:?}");
        }
    }
}
