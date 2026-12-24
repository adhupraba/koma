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
    /// Whether a submission returns the buffer, so that dropping this must not.
    submitted: bool,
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

    /// Lets `fill` write into a free buffer and unmaps it; `None`, without allocating, when every buffer is in use.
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
            #[allow(clippy::expect_used)]
            // invariant: buffers in the free pool are mapped for writing
            let mut mapped = buffer
                .slice(..)
                .get_mapped_range_mut()
                .expect("invariant: free staging buffer is mapped");
            fill(&mut mapped);
        }
        buffer.unmap();
        Some(PooledBuffer {
            buffer,
            pool: self.clone(),
            submitted: false,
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
        let returned = std::iter::repeat_with(|| {
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            self.free() == count
        })
        .take_while(|_| started.elapsed().as_secs() < 5)
        .any(|returned| returned);
        assert!(returned, "buffers did not return");
    }
}

impl PooledBuffer {
    /// The buffer to copy from.
    pub(crate) fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    /// Returns the buffer to its pool once the submission of `encoder`, which copies from it, has finished. An encoder
    /// that is dropped instead loses the buffer.
    pub(crate) fn return_on_submit(mut self, encoder: &wgpu::CommandEncoder) {
        self.submitted = true;
        encoder.map_buffer_on_submit(&self.buffer, wgpu::MapMode::Write, .., self.on_mapped());
    }

    /// What to do once the buffer is mapped again.
    fn on_mapped(&self) -> impl FnOnce(Result<(), wgpu::BufferAsyncError>) + Send + 'static {
        let (buffer, pool) = (self.buffer.clone(), self.pool.clone());
        move |result| pool.take_back(buffer, result.is_ok())
    }
}

impl Drop for PooledBuffer {
    fn drop(&mut self) {
        if !self.submitted {
            self.buffer
                .map_async(wgpu::MapMode::Write, .., self.on_mapped());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::testing::device;

    #[test]
    fn a_buffer_that_did_not_map_is_dropped() {
        let (device, _) = device();
        let pool = BufferPool::new(device, "test pool", 256, 1);
        let buffer = pool.write(|_| ()).unwrap();
        assert!(pool.write(|_| ()).is_none());
        pool.take_back(buffer.buffer().clone(), false);
        assert_eq!(pool.free(), 0);
        drop(buffer);
        pool.wait_for_free(device, 1);
    }
}
