use std::{
    alloc::{self, GlobalAlloc, Layout, System},
    cell::Cell,
    ptr,
};

use crate::memory_budget::MemoryBudget;

#[global_allocator]
static ALLOCATOR: BudgetedAllocator = BudgetedAllocator;

thread_local! {
    static CURRENT_BUDGET: Cell<*const MemoryBudget> = const { Cell::new(ptr::null()) };
}

pub(crate) fn with_budget<T>(budget: &MemoryBudget, work: impl FnOnce() -> T) -> T {
    let _scope = Scope::replace(budget);
    work()
}

pub(crate) fn without_budget<T>(work: impl FnOnce() -> T) -> T {
    let _scope = Scope::replace(ptr::null());
    work()
}

pub(crate) struct CallerBudget(*const MemoryBudget);

impl CallerBudget {
    pub(crate) fn enter<T>(&self, work: impl FnOnce() -> T) -> T {
        let _scope = Scope::replace(self.0);
        work()
    }
}

pub(crate) fn without_budget_for<T>(work: impl FnOnce(&CallerBudget) -> T) -> T {
    let caller = CallerBudget(CURRENT_BUDGET.try_with(Cell::get).unwrap_or(ptr::null()));
    without_budget(|| work(&caller))
}

struct Scope(*const MemoryBudget);

impl Scope {
    fn replace(budget: *const MemoryBudget) -> Self {
        Self(CURRENT_BUDGET.replace(budget))
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        CURRENT_BUDGET.set(self.0);
    }
}

#[expect(
    unsafe_code,
    reason = "The thread's budget pointer is only set by a Scope that borrows the budget until it is restored, or by a CallerBudget that cannot outlive the call that captured it from such a Scope"
)]
fn current_budget<'a>() -> Option<&'a MemoryBudget> {
    let budget = CURRENT_BUDGET.try_with(Cell::get).unwrap_or(ptr::null());
    unsafe { budget.as_ref() }
}

fn charged(allocation: *mut u8, bytes: usize) -> *mut u8 {
    if !allocation.is_null()
        && let Some(budget) = current_budget()
    {
        budget.charge(bytes);
    }
    allocation
}

fn release(bytes: usize) {
    if let Some(budget) = current_budget() {
        budget.release(bytes);
    }
}

#[expect(
    unsafe_code,
    reason = "A non-null zeroed allocation of the u8 array layout is a fully initialized Vec<u8> with that length and capacity"
)]
pub(crate) fn zeroed_bytes(len: usize) -> Option<Vec<u8>> {
    if len == 0 {
        return Some(Vec::new());
    }
    let layout = Layout::array::<u8>(len).ok()?;
    let pointer = unsafe { alloc::alloc_zeroed(layout) };
    (!pointer.is_null()).then(|| unsafe { Vec::from_raw_parts(pointer, len, len) })
}

struct BudgetedAllocator;

#[expect(
    unsafe_code,
    reason = "Every call forwards its pointer and layout to the system allocator unchanged"
)]
unsafe impl GlobalAlloc for BudgetedAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        charged(unsafe { System.alloc(layout) }, layout.size())
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        charged(unsafe { System.alloc_zeroed(layout) }, layout.size())
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        release(layout.size());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let allocation = unsafe { System.realloc(ptr, layout, new_size) };
        if !allocation.is_null() {
            release(layout.size());
        }
        charged(allocation, new_size)
    }
}
