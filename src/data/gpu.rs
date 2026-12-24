//! Use GPU Engine PDH counters as before, but resolve LUIDs through GDI
//! instead of loading the user-mode 3D drivers to enumerate DXGI devices.
use windows::{
    Wdk::Graphics::Direct3D::*,
    Win32::System::Performance::*,
    core::{PCWSTR, w},
};

pub(super) struct Gpu {
    query: PDH_HQUERY,
    engine: PDH_HCOUNTER,
    buffer: Vec<u64>,
    adapters: Vec<Adapter>,
}

struct Adapter {
    id: u64,
    model: String,
    usage: Option<f64>,
}

fn adapters() -> Vec<Adapter> {
    let mut out = Vec::new();
    unsafe {
        let mut list = D3DKMT_ENUMADAPTERS2::default();
        if D3DKMTEnumAdapters2(&mut list).is_err() || list.NumAdapters == 0 {
            return out;
        }
        let mut devices = vec![D3DKMT_ADAPTERINFO::default(); list.NumAdapters as usize];
        list.pAdapters = devices.as_mut_ptr();
        if D3DKMTEnumAdapters2(&mut list).is_err() {
            return out;
        }
        for dev in devices.iter().take(list.NumAdapters as usize) {
            let mut info = D3DKMT_ADAPTERREGISTRYINFO::default();
            let mut query = D3DKMT_QUERYADAPTERINFO {
                hAdapter: dev.hAdapter,
                Type: KMTQAITYPE_ADAPTERREGISTRYINFO,
                pPrivateDriverData: std::ptr::from_mut(&mut info).cast(),
                PrivateDriverDataSize: size_of_val(&info) as u32,
            };
            if D3DKMTQueryAdapterInfo(&mut query).is_err() {
                query.Type = KMTQAITYPE_ADAPTERREGISTRYINFO_RENDER;
                let _ = D3DKMTQueryAdapterInfo(&mut query);
            }
            let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER {
                hAdapter: dev.hAdapter,
            });
            let name = info
                .AdapterString
                .split(|&c| c == 0)
                .next()
                .unwrap_or_default();
            let id = ((dev.AdapterLuid.HighPart as u64) << 32) | dev.AdapterLuid.LowPart as u64;
            out.push(Adapter {
                id,
                model: String::from_utf16_lossy(name),
                usage: None,
            });
        }
    }
    out
}

fn luid(name: &[u16]) -> Option<u64> {
    // pid_N_luid_0xHHHHHHHH_0xLLLLLLLL_phys_N_eng_N_engtype_...
    let mut parts = name.split(|&c| c == b'_' as u16);
    parts.find(|s| *s == [108, 117, 105, 100])?;
    let mut hex = || {
        let part = parts.next()?.strip_prefix(&[48, 120])?;
        if part.is_empty() || part.len() > 8 {
            return None;
        }
        part.iter().try_fold(0u64, |v, c| {
            Some(v * 16 + char::from_u32(*c as u32)?.to_digit(16)? as u64)
        })
    };
    Some(hex()? << 32 | hex()?)
}

impl Gpu {
    pub(super) fn new() -> Option<Self> {
        unsafe {
            let mut query = PDH_HQUERY::default();
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != 0 {
                return None;
            }
            let mut gpu = Self {
                query,
                engine: Default::default(),
                buffer: Vec::new(),
                adapters: adapters(),
            };
            if PdhAddEnglishCounterW(
                query,
                w!(r"\GPU Engine(*)\Utilization Percentage"),
                0,
                &mut gpu.engine,
            ) != 0
            {
                return None;
            }
            Some(gpu)
        }
    }

    pub(super) fn sample(&mut self, model: &mut String) -> Option<f32> {
        for a in &mut self.adapters {
            a.usage = None;
        }
        let mut bytes = 0;
        let mut count = 0;
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
            }
            PdhGetFormattedCounterArrayW(self.engine, PDH_FMT_DOUBLE, &mut bytes, &mut count, None);
            if bytes == 0 {
                return None;
            }
            self.buffer.resize((bytes as usize).div_ceil(8), 0);
            let ptr = self
                .buffer
                .as_mut_ptr()
                .cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if PdhGetFormattedCounterArrayW(
                self.engine,
                PDH_FMT_DOUBLE,
                &mut bytes,
                &mut count,
                Some(ptr),
            ) != 0
                || count as usize > self.buffer.len() * 8 / size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>()
            {
                return None;
            }
            let mut refreshed = false;
            for item in std::slice::from_raw_parts(ptr, count as usize) {
                if item.szName.is_null() || item.FmtValue.CStatus > 1 {
                    continue;
                }
                let Some(id) = luid(item.szName.as_wide()) else {
                    continue;
                };
                let value = item.FmtValue.Anonymous.doubleValue;
                if !value.is_finite() || value < 0. {
                    continue;
                }
                if !refreshed && !self.adapters.iter().any(|a| a.id == id) {
                    refreshed = true;
                    for a in adapters() {
                        if !self.adapters.iter().any(|old| old.id == a.id) {
                            self.adapters.push(a);
                        }
                    }
                }
                if let Some(a) = self.adapters.iter_mut().find(|a| a.id == id) {
                    *a.usage.get_or_insert(0.) += value;
                } else {
                    self.adapters.push(Adapter {
                        id,
                        model: String::new(),
                        usage: Some(value),
                    });
                }
            }
        }
        let best = self
            .adapters
            .iter()
            .filter_map(|a| Some((a, a.usage?)))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        model.clear();
        model.push_str(
            best.map(|v| v.0)
                .or_else(|| self.adapters.first())
                .map(|a| a.model.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("Busiest adapter"),
        );
        best.map(|(_, v)| v.clamp(0., 100.) as f32)
    }
}
impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

#[test]
fn engine_identity() {
    let name = "pid_19_luid_0x00000001_0x0001B6ab_phys_0_eng_3_engtype_3D"
        .encode_utf16()
        .collect::<Vec<_>>();
    assert_eq!(luid(&name), Some(0x10001b6ab));
    assert_eq!(luid(&name[..20]), None);
}
