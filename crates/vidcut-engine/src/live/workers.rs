use std::sync::mpsc::Sender;

type Job = Box<dyn FnOnce() + Send>;

pub(crate) struct Workers {
    tx: Sender<Job>,
}

impl Workers {
    pub(in crate::live) fn from_sender(tx: Sender<Job>) -> Self {
        Self { tx }
    }

    pub(crate) fn run(&self, job: impl FnOnce() + Send + 'static) {
        let _ = self.tx.send(Box::new(job));
    }
}
