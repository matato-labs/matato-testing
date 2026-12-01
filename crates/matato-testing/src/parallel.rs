use serde::Deserialize;
use std::{io, thread};

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunMode {
    #[default]
    Sequential,
    Parallel,
}

// Start the whole batch before joining. Return results in input order.
pub(crate) fn map<I: Send, T: Send>(
    items: impl IntoIterator<Item = I>,
    run: impl Fn(I) -> T + Sync,
) -> Vec<io::Result<T>> {
    thread::scope(|scope| {
        let run = &run;
        let workers: Vec<_> = items
            .into_iter()
            .map(|item| thread::Builder::new().spawn_scoped(scope, move || run(item)))
            .collect();
        workers
            .into_iter()
            .map(|worker| {
                worker.map(|worker| {
                    worker
                        .join()
                        .unwrap_or_else(|e| std::panic::resume_unwind(e))
                })
            })
            .collect()
    })
}
