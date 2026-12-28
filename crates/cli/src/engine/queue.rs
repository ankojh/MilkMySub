//! Only the worker touches the queue. Snapshots never contain input or results.
use super::{EngineEvent, Worker};
use mms_dispatch::{LimitsForm, Package, Queue, Queued, Refused, TaskForm};
use mms_storage::{TaskChange, TaskResult};
use std::path::PathBuf;

pub enum QueueOp {
    Switch(bool),
    Limits(LimitsForm),
    Add(TaskForm, PathBuf),
    Edit(i64, TaskForm),
    Replace(i64, PathBuf),
    Change(i64, TaskChange),
    Preview(i64),
    Approve(i64, String),
    Result(i64),
}

pub enum QueueReply {
    Saved(&'static str),
    Added,
    Review {
        task: Box<Queued>,
        package: Package,
        changed: bool,
    },
    Result(TaskResult),
}

impl QueueOp {
    pub fn is_read(&self) -> bool {
        matches!(self, Self::Preview(_) | Self::Result(_))
    }

    pub fn apply(self, queue: &Queue) -> Result<QueueReply, Refused> {
        let note = match self {
            Self::Switch(on) => {
                queue.switch(on)?;
                if on {
                    "Task queue switched on."
                } else {
                    "Task queue switched off. All approvals ended."
                }
            }
            Self::Limits(form) => {
                queue.set_limits(&form)?;
                "Queue limits saved."
            }
            Self::Add(form, path) => {
                queue.add(&form, &|| Some(path.clone()))?;
                return Ok(QueueReply::Added);
            }
            Self::Edit(id, form) => {
                queue.edit(id, &form)?;
                "Task saved. Review it again to approve."
            }
            Self::Replace(id, path) => {
                queue.replace_input(id, &|| Some(path.clone()))?;
                "File replaced. Review the new copy to approve."
            }
            Self::Change(id, action) => {
                queue.change(id, action)?;
                match action {
                    TaskChange::Up => "Task moved up.",
                    TaskChange::Down => "Task moved down.",
                    TaskChange::Pause => "Task paused.",
                    TaskChange::Resume => "Task resumed.",
                    TaskChange::Cancel => "Task stopped. Approval ended.",
                    TaskChange::Remove => "Task, saved input and result removed.",
                    TaskChange::DeleteResult => "Result deleted.",
                }
            }
            Self::Result(id) => return queue.result(id).map(QueueReply::Result),
            Self::Preview(id) => return review(queue, id, false),
            Self::Approve(id, digest) => match queue.approve(id, &digest) {
                Ok(()) => "Task approved. No provider can run tasks in this version.",
                Err(why) if matches!(why, Refused::Outdated | Refused::NotPossible(_)) => {
                    // A missing subscription can mask an edit to the task.
                    let latest = review(queue, id, true)?;
                    if matches!(&latest, QueueReply::Review { package, .. } if package.digest != digest)
                    {
                        return Ok(latest);
                    }
                    return Err(why);
                }
                Err(other) => return Err(other),
            },
        };
        Ok(QueueReply::Saved(note))
    }
}

fn review(queue: &Queue, id: i64, changed: bool) -> Result<QueueReply, Refused> {
    let view = queue.view().ok_or(Refused::NotSaved)?;
    let task = view
        .tasks
        .into_iter()
        .find(|t| t.id == id)
        .ok_or(Refused::Outdated)?;
    Ok(QueueReply::Review {
        task: Box::new(task),
        package: queue.preview(id)?,
        changed,
    })
}

impl Worker {
    pub(super) fn queue_op(&mut self, request_id: u64, op: QueueOp) {
        let write = !op.is_read();
        let result = op.apply(&self.queue);
        if write {
            if let Some(runner) = self.loops.runner.get() {
                runner.wake();
            }
            // Deliver the new order before the UI enables the next action.
            self.publish_snapshot();
        }
        let _ = self
            .ui_tx
            .send(EngineEvent::QueueDone { request_id, result });
    }
}
