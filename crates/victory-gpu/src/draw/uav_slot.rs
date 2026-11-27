//! (Local, 2026-11-27 evening) The slot of the bound view heap that a clear of
//! an unordered access view names (`crate::list` `uav_clear`).
//!
//! The host's `ClearUnorderedAccessView*` takes the view twice: in a heap the
//! card does not see (read when the call is recorded) and in the view heap the
//! list has bound (read when the list runs). The second is a dynamic slot of
//! that heap, taken and given back as a table's slots are.

use super::*;

impl State {
    /// A dynamic slot of the host view heap behind the title's bound view
    /// heap, made the host's view of `view`, and its shader-visible handle;
    /// held until the list has run, as the slots of its tables are. A list
    /// that has no view heap of the title's gets the largest one
    /// ([`crate::descriptor::lent_heap`]), as a dispatch without one does. The
    /// host list is given the heaps first if it does not have them, as
    /// [`State::bind`] gives them (a later draw finds them set, or sets its
    /// own). `None`: no host view heap, or no free slot.
    pub(crate) fn uav_clear_slot(&mut self, list: &HostList, view: &View) -> Option<D3D12_GPU_DESCRIPTOR_HANDLE> {
        let heap_at = match self.heaps[0] {
            0 => crate::descriptor::lent_heap()?,
            h => h,
        };
        let heap = crate::descriptor::heap(heap_at as This);
        if heap.samplers() {
            return None;
        }
        let host = heap.host()?;
        let wanted = [heap_at, self.heaps[1]];
        if !self.host_heaps_set || self.host_heaps != wanted {
            // As `State::bind` sets them: the view heap and the sampler heap,
            // or the fallbacks where the title bound none.
            let mut sampler_heap: Option<ID3D12DescriptorHeap> = None;
            if wanted[1] != 0 {
                let title_heap = crate::descriptor::heap(wanted[1] as This);
                if title_heap.samplers() {
                    sampler_heap = title_heap.host().map(|h| h.heap.clone());
                }
            }
            if sampler_heap.is_none() {
                sampler_heap = crate::host::host().and_then(|h| h.fallback_sampler_heap().cloned());
            }
            let mut heaps: Vec<Option<ID3D12DescriptorHeap>> = Vec::with_capacity(2);
            list.keep(&host.heap);
            heaps.push(Some(host.heap.clone()));
            if let Some(h) = sampler_heap {
                list.keep(&h);
                heaps.push(Some(h));
            }
            // SAFETY: an open list and shader-visible heaps.
            unsafe { list.list.SetDescriptorHeaps(&heaps) };
            // A lent heap is not the title's: the next draw sets the title's
            // own (`State::bind` compares with `heaps`).
            self.host_heaps = wanted;
            self.host_heaps_set = true;
            // A root signature with directly indexed heaps is set after them.
            self.host_roots = [0; 2];
        }
        let index = host.dynamic(1).or_else(|| {
            crate::host::settle_for_fence();
            host.dynamic(1)
        })?;
        self.dynamic.push((heap_at, index, 1));
        host.make_at(index, view);
        Some(host.gpu_handle(index))
    }
}
