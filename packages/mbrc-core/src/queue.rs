use crate::ffi::dtos::NowPlayingQueueParams;
use crate::protocol::messages::QueueType;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueIntent<'a> {
    Append,
    Next,
    Replace,
    ReplaceAt(Option<&'a str>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionError {
    Empty,
    InvalidSource,
    OutsideSelection,
}

#[derive(Debug)]
pub struct QueuePlan<'a> {
    intent: QueueIntent<'a>,
    files: Vec<String>,
}

impl<'a> QueueIntent<'a> {
    pub fn mode(self) -> QueueType {
        match self {
            Self::Append => QueueType::Last,
            Self::Next => QueueType::Next,
            Self::Replace => QueueType::PlayNow,
            Self::ReplaceAt(_) => QueueType::AddAndPlay,
        }
    }

    pub fn bind(self, files: Vec<String>) -> Result<QueuePlan<'a>, SelectionError> {
        if files
            .iter()
            .any(|source| source.trim().is_empty() || source.contains('\0'))
        {
            return Err(SelectionError::InvalidSource);
        }
        if let Self::ReplaceAt(Some(target)) = self
            && !files.iter().any(|file| file == target)
        {
            return Err(SelectionError::OutsideSelection);
        }
        if files.is_empty() {
            return Err(SelectionError::Empty);
        }
        Ok(QueuePlan {
            intent: self,
            files,
        })
    }
}

impl QueuePlan<'_> {
    pub fn mode(&self) -> QueueType {
        self.intent.mode()
    }

    pub fn count(&self) -> usize {
        self.files.len()
    }
}

impl From<QueuePlan<'_>> for NowPlayingQueueParams {
    fn from(plan: QueuePlan<'_>) -> Self {
        Self {
            queue_type: plan.mode(),
            files: plan.files,
            play: match plan.intent {
                QueueIntent::ReplaceAt(Some(target)) => target.to_owned(),
                _ => String::new(),
            },
        }
    }
}
