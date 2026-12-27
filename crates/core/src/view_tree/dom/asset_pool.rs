//! Bounded fixed-size worker pool for non-Tokio disk/remote media loading.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, OnceLock};

const MAX_ASSET_WORKERS: usize = 4;
const MAX_QUEUED_JOBS: usize = 1024;

type AssetJob = Box<dyn FnOnce() + Send>;

struct PoolShared {
    queue: Mutex<VecDeque<AssetJob>>,
    cv: Condvar,
}

struct BoundedAssetPool {
    shared: Arc<PoolShared>,
    worker_count: usize,
}

fn lock_queue(shared: &PoolShared) -> std::sync::MutexGuard<'_, VecDeque<AssetJob>> {
    match shared.queue.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    }
}

impl BoundedAssetPool {
    fn new() -> Self {
        let shared = Arc::new(PoolShared {
            queue: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
        });
        let mut worker_count = 0usize;
        for idx in 0..MAX_ASSET_WORKERS {
            let shared_c = Arc::clone(&shared);
            if std::thread::Builder::new()
                .name(format!("krui-asset-{idx}"))
                .spawn(move || worker_loop(&shared_c))
                .is_ok()
            {
                worker_count += 1;
            }
        }
        Self {
            shared,
            worker_count,
        }
    }
}

fn worker_loop(shared: &PoolShared) {
    loop {
        let job = {
            let mut guard = lock_queue(shared);
            while guard.is_empty() {
                guard = match shared.cv.wait(guard) {
                    Ok(g) => g,
                    Err(poisoned) => poisoned.into_inner(),
                };
            }
            guard.pop_front()
        };
        if let Some(run) = job {
            drop(std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)));
        }
    }
}

fn global_pool() -> &'static BoundedAssetPool {
    static POOL: OnceLock<BoundedAssetPool> = OnceLock::new();
    POOL.get_or_init(BoundedAssetPool::new)
}

pub(crate) fn try_enqueue(job: impl FnOnce() + Send + 'static) -> Result<(), String> {
    let pool = global_pool();
    if pool.worker_count == 0 {
        return Err("Asset worker pool failed to spawn any worker threads".to_string());
    }
    let mut guard = lock_queue(&pool.shared);
    if guard.len() >= MAX_QUEUED_JOBS {
        return Err(format!(
            "Asset worker pool queue saturated ({MAX_QUEUED_JOBS} pending jobs)"
        ));
    }
    guard.push_back(Box::new(job));
    pool.shared.cv.notify_one();
    Ok(())
}
