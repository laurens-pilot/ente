use std::fmt;

use esp_idf_svc::sys::{
    MALLOC_CAP_INTERNAL, MALLOC_CAP_SPIRAM, heap_caps_get_free_size,
    heap_caps_get_minimum_free_size,
};

const KIB: usize = 1024;

#[derive(Clone, Copy)]
pub struct Memory {
    psram_free: usize,
    psram_lowest: usize,
    internal_free: usize,
    internal_lowest: usize,
}

impl Memory {
    #[expect(
        unsafe_code,
        reason = "ESP-IDF heap statistics are thread-safe C getters without preconditions"
    )]
    pub fn now() -> Self {
        unsafe {
            Self {
                psram_free: heap_caps_get_free_size(MALLOC_CAP_SPIRAM),
                psram_lowest: heap_caps_get_minimum_free_size(MALLOC_CAP_SPIRAM),
                internal_free: heap_caps_get_free_size(MALLOC_CAP_INTERNAL),
                internal_lowest: heap_caps_get_minimum_free_size(MALLOC_CAP_INTERNAL),
            }
        }
    }

    pub fn peak_since(&self, start: &Self) -> Peak {
        Peak {
            psram: start.psram_free.saturating_sub(self.psram_lowest),
            psram_exact: self.psram_lowest < start.psram_lowest,
            internal: start.internal_free.saturating_sub(self.internal_lowest),
            internal_exact: self.internal_lowest < start.internal_lowest,
        }
    }
}

impl fmt::Display for Memory {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "PSRAM free {} KiB (lowest {} KiB), internal free {} KiB (lowest {} KiB)",
            self.psram_free / KIB,
            self.psram_lowest / KIB,
            self.internal_free / KIB,
            self.internal_lowest / KIB
        )
    }
}

pub struct Peak {
    psram: usize,
    psram_exact: bool,
    internal: usize,
    internal_exact: bool,
}

impl fmt::Display for Peak {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bound = |exact: bool| if exact { "" } else { "at most " };
        write!(
            formatter,
            "peak PSRAM use {}{} KiB, peak internal use {}{} KiB",
            bound(self.psram_exact),
            self.psram / KIB,
            bound(self.internal_exact),
            self.internal / KIB
        )
    }
}
