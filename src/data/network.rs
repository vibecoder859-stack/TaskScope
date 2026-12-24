use windows::{
    Win32::NetworkManagement::{IpHelper::*, Ndis::MediaConnectStateDisconnected},
    core::GUID,
};

#[derive(Default)]
pub(super) struct Network {
    previous: Vec<(GUID, u64, u64)>,
    current: Vec<(GUID, u64, u64)>,
}

impl Network {
    pub(super) fn sample(&mut self, seconds: Option<f64>) -> Option<f32> {
        let mut table = std::ptr::null_mut();
        self.current.clear();
        unsafe {
            if GetIfTable2(&mut table).is_err() || table.is_null() {
                self.previous.clear();
                return None;
            }
            // Keep the existing physical-interface selection and suppress
            // duplicate software interfaces sharing the same GUID suffix.
            let rows = std::slice::from_raw_parts(
                std::ptr::addr_of!((*table).Table).cast::<MIB_IF_ROW2>(),
                (*table).NumEntries as usize,
            );
            for r in rows {
                if (r.TransmitLinkSpeed != 0 || r.ReceiveLinkSpeed != 0)
                    && r.MediaConnectState != MediaConnectStateDisconnected
                    && r.PhysicalAddressLength != 0
                {
                    self.current
                        .push((r.InterfaceGuid, r.InOctets, r.OutOctets));
                }
            }
            FreeMibTable(table.cast());
        }
        let mut total = None;
        for (id, rx, tx) in &self.current {
            if self
                .current
                .iter()
                .filter(|(other, _, _)| {
                    (other.data2, other.data3, other.data4) == (id.data2, id.data3, id.data4)
                })
                .count()
                > 1
            {
                continue;
            }
            if let Some((_, r, t)) = self.previous.iter().find(|(other, _, _)| other == id) {
                *total.get_or_insert(0.) +=
                    rx.saturating_sub(*r) as f64 + tx.saturating_sub(*t) as f64;
            }
        }
        std::mem::swap(&mut self.previous, &mut self.current);
        Some((total? / seconds?) as f32)
    }
}
