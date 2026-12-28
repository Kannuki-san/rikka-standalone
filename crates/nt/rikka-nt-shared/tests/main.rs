mod descriptor;
mod heap;
mod lock;

#[global_allocator]
static HEAP: rikka_nt_shared::Heap = rikka_nt_shared::Heap;
