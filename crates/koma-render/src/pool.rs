//! Upload buffers that are filled on one thread, copied by the GPU and used again (step 5 design, section 5.5).

use std::sync::{Arc, Mutex};

/// A fixed set of equal upload buffers. Those in the pool are mapped for writing; the others are being filled, wait in
/// a [`PooledBuffer`] or are in use by the GPU.
#[derive(Clone)]
pub(crate) struct BufferPool {
    free: Arc<Mutex<Vec<wgpu::Buffer>>>,
}

/// A filled, unmapped buffer. Dropping it maps it again and returns it to its pool, which takes a later submit or poll.
pub(crate) struct PooledBuffer {
    buffer: wgpu::Buffer,
    pool: BufferPool,
    /// Whether a submission has mapped the buffer or failed to, so that dropping this must not map it.
    settled: bool,
}

impl BufferPool {
    /// Allocates `count` mapped buffers of `size` bytes, a multiple of 4.
    pub(crate) fn new(device: &wgpu::Device, label: &str, size: u64, count: usize) -> Self {
        let buffers = (0..count)
            .map(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size,
                    usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: true,
                })
            })
            .collect();
        Self {
            free: Arc::new(Mutex::new(buffers)),
        }
    }

    /// Lets `fill` write into a free buffer and unmaps it; `None`, without allocating, when every buffer is in use. A
    /// buffer that is not mapped is dropped, also with `None`: a lost device creates such buffers.
    pub(crate) fn write(
        &self,
        fill: impl FnOnce(&mut wgpu::BufferViewMut),
    ) -> Option<PooledBuffer> {
        #[allow(clippy::expect_used)] // invariant: nothing panics while the lock is held
        let buffer = self
            .free
            .lock()
            .expect("invariant: staging pool mutex is not poisoned")
            .pop()?;
        {
            let mut mapped = buffer.slice(..).get_mapped_range_mut().ok()?;
            fill(&mut mapped);
        }
        buffer.unmap();
        Some(PooledBuffer {
            buffer,
            pool: self.clone(),
            settled: false,
        })
    }

    /// Takes `buffer` back when mapping it succeeded; otherwise its device is lost and it is dropped.
    fn take_back(&self, buffer: wgpu::Buffer, mapped: bool) {
        if mapped {
            #[allow(clippy::expect_used)] // invariant: nothing panics while the lock is held
            self.free
                .lock()
                .expect("invariant: staging pool mutex is not poisoned")
                .push(buffer);
        }
    }

    /// The number of buffers ready to be filled.
    #[cfg(test)]
    pub(crate) fn free(&self) -> usize {
        self.free.lock().unwrap().len()
    }

    /// Polls `device` until `count` buffers are free. Another test's poll may be the one that runs the callbacks, so a
    /// single poll here is not enough.
    #[cfg(test)]
    pub(crate) fn wait_for_free(&self, device: &wgpu::Device, count: usize) {
        let started = std::time::Instant::now();
        // The result of a poll counts however long it took: it waits for every submission of the shared device, which on
        // a software adapter can be long. `|` keeps both sides running, for the coverage gate.
        let returned = std::iter::repeat_with(|| {
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            (self.free() == count, started.elapsed().as_secs() >= 5)
        })
        .find(|&(returned, late)| returned | late)
        .is_some_and(|(returned, _)| returned);
        assert!(returned, "buffers did not return");
    }
}

impl PooledBuffer {
    /// The buffer to copy from.
    pub(crate) fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    /// Returns the buffer to its pool once the submission of `encoder`, which copies from it, has finished. An encoder
    /// that is dropped instead drops the callback, and `self` with it, which returns the buffer too.
    pub(crate) fn return_on_submit(mut self, encoder: &wgpu::CommandEncoder) {
        let buffer = self.buffer.clone();
        encoder.map_buffer_on_submit(&buffer, wgpu::MapMode::Write, .., move |result| {
            self.settled = true;
            self.pool.take_back(self.buffer.clone(), result.is_ok());
        });
    }
}

impl Drop for PooledBuffer {
    fn drop(&mut self) {
        if !self.settled {
            let (buffer, pool) = (self.buffer.clone(), self.pool.clone());
            self.buffer
                .map_async(wgpu::MapMode::Write, .., move |result| {
                    pool.take_back(buffer, result.is_ok());
                });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::testing::device;

    fn nothing(_: &mut wgpu::BufferViewMut) {}

    #[test]
    fn a_buffer_that_did_not_map_is_dropped() {
        let (device, _) = device();
        let pool = BufferPool::new(device, "test pool", 256, 1);
        let buffer = pool.write(nothing).unwrap();
        assert!(pool.write(nothing).is_none());
        pool.take_back(buffer.buffer().clone(), false);
        assert_eq!(pool.free(), 0);
        drop(buffer);
        pool.wait_for_free(device, 1);
    }

    #[test]
    fn a_free_buffer_that_is_not_mapped_is_dropped_without_a_panic() {
        // A lost device gives such buffers: none it creates can be mapped.
        let (device, _) = device();
        let pool = BufferPool::new(device, "test pool", 256, 1);
        let unmapped = pool.write(nothing).unwrap();
        pool.take_back(unmapped.buffer().clone(), true);
        assert!(pool.write(nothing).is_none());
        assert_eq!(pool.free(), 0);
    }

    #[test]
    fn a_dropped_encoder_gives_its_buffer_back() {
        let (device, _) = device();
        let pool = BufferPool::new(device, "test pool", 256, 1);
        let buffer = pool.write(nothing).unwrap();
        let encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        buffer.return_on_submit(&encoder);
        assert_eq!(pool.free(), 0);
        drop(encoder);
        pool.wait_for_free(device, 1);
        assert!(pool.write(nothing).is_some());
    }
}
