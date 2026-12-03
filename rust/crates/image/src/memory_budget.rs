use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use crate::allocator;

pub(crate) struct MemoryBudget {
    limit: isize,
    used: AtomicIsize,
    exceeded: AtomicBool,
}

impl MemoryBudget {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            limit: signed(limit),
            used: AtomicIsize::new(0),
            exceeded: AtomicBool::new(false),
        }
    }

    pub(crate) fn enter<T>(&self, work: impl FnOnce() -> T) -> T {
        allocator::with_budget(self, work)
    }

    pub(crate) fn suspend<T>(work: impl FnOnce() -> T) -> T {
        allocator::without_budget(work)
    }

    pub(crate) fn in_place_scope<'scope, T>(
        pool: &rayon::ThreadPool,
        work: impl FnOnce(&rayon::Scope<'scope>) -> T,
    ) -> T {
        allocator::without_budget_for(|caller| {
            pool.in_place_scope(|scope| caller.enter(|| work(scope)))
        })
    }

    pub(crate) fn charge(&self, bytes: usize) {
        let bytes = signed(bytes);
        let used = self
            .used
            .fetch_add(bytes, Ordering::Relaxed)
            .saturating_add(bytes);
        if used > self.limit {
            self.exceeded.store(true, Ordering::Relaxed);
        }
    }

    pub(crate) fn release(&self, bytes: usize) {
        self.used.fetch_sub(signed(bytes), Ordering::Relaxed);
    }

    pub(crate) fn is_exceeded(&self) -> bool {
        self.exceeded.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(crate) fn used_bytes(&self) -> isize {
        self.used.load(Ordering::Relaxed)
    }
}

fn signed(bytes: usize) -> isize {
    isize::try_from(bytes).unwrap_or(isize::MAX)
}

#[cfg(test)]
mod tests {
    use std::hint::black_box;

    use super::MemoryBudget;

    #[test]
    fn allocations_past_the_limit_succeed_and_exceed_the_budget() {
        let budget = MemoryBudget::new(1 << 20);
        let exceeded = budget.enter(|| {
            let _within = black_box(vec![0u8; 1 << 20]);
            let at_limit = budget.is_exceeded();
            let _beyond = black_box(vec![0u8; 1]);
            (at_limit, budget.is_exceeded())
        });

        assert_eq!(exceeded, (false, true));
    }

    #[test]
    fn stays_exceeded_after_usage_drops_back_under_the_limit() {
        let budget = MemoryBudget::new(0);
        budget.enter(|| drop(black_box(vec![0u8; 1])));

        assert_eq!(budget.used_bytes(), 0);
        assert!(budget.is_exceeded());
    }

    #[test]
    fn frees_return_their_bytes_to_the_budget() {
        let budget = MemoryBudget::new(usize::MAX);
        let used = budget.enter(|| {
            let block = black_box(vec![0u8; 1 << 20]);
            let held = budget.used_bytes();
            drop(block);
            (held, budget.used_bytes())
        });

        assert_eq!(used, (1 << 20, 0));
    }

    #[test]
    fn reallocations_charge_growth_and_release_shrinkage() {
        let budget = MemoryBudget::new(usize::MAX);
        let used = budget.enter(|| {
            let mut block = black_box(Vec::<u8>::with_capacity(1024));
            block.reserve_exact(4096);
            let grown = budget.used_bytes();
            block.shrink_to(512);
            let shrunk = budget.used_bytes();
            drop(block);
            (grown, shrunk, budget.used_bytes())
        });

        assert_eq!(used, (4096, 512, 0));
    }

    #[test]
    fn in_place_scope_charges_only_the_calling_work() {
        for threads in [1, 4] {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            let budget = MemoryBudget::new(usize::MAX);
            let charge = || {
                budget.enter(|| {
                    MemoryBudget::in_place_scope(&pool, |scope| {
                        for _ in 0..8 {
                            MemoryBudget::suspend(|| {
                                scope.spawn(|_| drop(black_box(vec![0u8; 1 << 16])));
                            });
                        }
                        let block = black_box(vec![0u8; 1 << 20]);
                        let held = budget.used_bytes();
                        drop(block);
                        held
                    })
                })
            };
            for (caller, held) in [
                ("pool worker", pool.install(charge)),
                ("other thread", charge()),
            ] {
                assert!(held >= 1 << 20, "{threads} threads, {caller}");
            }
            assert_eq!(budget.used_bytes(), 0, "{threads} threads");
        }
    }

    #[test]
    fn charges_only_allocations_inside_the_scope() {
        let budget = MemoryBudget::new(usize::MAX);
        let _unscoped = black_box(vec![0u8; 1 << 20]);
        let _suspended = budget.enter(|| MemoryBudget::suspend(|| black_box(vec![0u8; 1 << 20])));

        assert_eq!(budget.used_bytes(), 0);
    }
}
