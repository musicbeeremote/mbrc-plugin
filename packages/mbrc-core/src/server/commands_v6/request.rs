use mbrc_wire::v6::ErrorCode;
use serde_json::Value;

use super::spelling::V6Name;
use super::{
    Ctx, Empty, OpResult, V6Error, dispatch_domain, library, media, opt_str, podcast,
    refuse_guarded_paths, reply, req_i64, req_str, req_str_array,
};
use crate::media::MediaSource;
use crate::protocol::messages::QueueType;
use crate::queue::{QueueIntent, QueuePlan, SelectionError};
use crate::server::permissions::{Action, v6};

pub(crate) struct Request<'a> {
    data: &'a Value,
    command: Command<'a>,
}

enum Command<'a> {
    Tracks(QueuePlan<'a>),
    Folder(super::folders::FolderQueue<'a>),
    Library(library::QueueRequest<'a>),
    Media(MediaSource, library::QueueRequest<'a>),
    Episode {
        intent: QueueIntent<'a>,
        id: &'a str,
        index: i64,
    },
    Other(&'a str),
}

pub(super) fn placement(data: &Value) -> Result<QueueIntent<'_>, V6Error> {
    let mode = queue_mode(data)?;
    let play = opt_str(data, "play")?.filter(|s| !s.is_empty());
    match (mode, play) {
        (QueueType::Last, None) => Ok(QueueIntent::Append),
        (QueueType::Next, None) => Ok(QueueIntent::Next),
        (QueueType::PlayNow, None) => Ok(QueueIntent::Replace),
        (QueueType::AddAndPlay | QueueType::PlayNow, target) => Ok(QueueIntent::ReplaceAt(target)),
        _ => Err(V6Error::field(
            ErrorCode::InvalidField,
            "play",
            "Only a replacement can select a starting track",
        )),
    }
}

pub(super) fn selection_error(error: SelectionError) -> V6Error {
    let (field, message) = match error {
        SelectionError::Empty => ("srcs", "Expected at least one source"),
        SelectionError::InvalidSource => ("srcs", "Every queue entry needs a source"),
        SelectionError::OutsideSelection => ("play", "Track is outside the playable selection"),
    };
    V6Error::field(ErrorCode::InvalidField, field, message)
}

fn episode_intent(data: &Value) -> Result<QueueIntent<'_>, V6Error> {
    let intent = placement(data)?;
    reject_target(data)?;
    if matches!(intent, QueueIntent::ReplaceAt(_)) {
        return Err(V6Error::field(
            ErrorCode::InvalidField,
            "mode",
            "An episode supports now, next or last",
        ));
    }
    Ok(intent)
}

fn reject_target(data: &Value) -> Result<(), V6Error> {
    if opt_str(data, "play")?.is_some_and(|s| !s.is_empty()) {
        return Err(V6Error::field(
            ErrorCode::InvalidField,
            "play",
            "This operation chooses its own starting track",
        ));
    }
    Ok(())
}

fn queue_mode(data: &Value) -> Result<QueueType, V6Error> {
    QueueType::from_v6(req_str(data, "mode")?).map_err(|mut error| {
        error.field = Some("mode".into());
        error
    })
}

impl<'a> Request<'a> {
    pub(crate) fn parse(op: &'a str, data: &'a Value) -> Result<Self, V6Error> {
        let command = match op {
            "now_playing_queue" => Command::Tracks(
                placement(data)?
                    .bind(req_str_array(data, "srcs")?)
                    .map_err(selection_error)?,
            ),
            "library_play_all" | "playlist_play" => {
                reject_target(data)?;
                if data.get("mode").is_some() {
                    return Err(V6Error::field(
                        ErrorCode::InvalidField,
                        "mode",
                        "This operation always replaces the queue",
                    ));
                }
                Command::Other(op)
            }
            "library_queue" => Command::Library(library::QueueRequest::parse(data)?),
            "library_folder_queue" => Command::Folder(super::folders::FolderQueue::parse(data)?),
            "media_queue" => {
                let request = library::QueueRequest::parse(data)?;
                Command::Media(media::source(data)?, request)
            }
            "podcast_episode_play" => Command::Episode {
                intent: episode_intent(data)?,
                id: req_str(data, "id")?,
                index: req_i64(data, "index")?,
            },
            _ => Command::Other(op),
        };
        Ok(Self { data, command })
    }

    pub(crate) fn action(&self) -> Option<Action> {
        Some(match &self.command {
            Command::Tracks(plan) => Action::queue(plan.mode(), Some(plan.count())),
            Command::Folder(request) => Action::queue(request.placement.intent.mode(), None),
            Command::Library(request) | Command::Media(_, request) => {
                Action::queue(request.intent.mode(), None)
            }
            Command::Episode { intent, .. } => Action::queue(intent.mode(), Some(1)),
            Command::Other(op) => return v6::action(op),
        })
    }

    pub(crate) fn dispatch(self, ctx: &Ctx) -> Option<OpResult> {
        let p = ctx.providers;
        if let Err(error) = refuse_guarded_paths(self.data, p, ctx.metadata_cache) {
            return Some(Err(error));
        }
        self.execute(ctx)
    }

    pub(super) fn execute(self, ctx: &Ctx) -> Option<OpResult> {
        let p = ctx.providers;
        Some(match self.command {
            Command::Tracks(plan) => ctx
                .edit_queue(|| p.queue(plan))
                .and_then(|_| reply(&Empty {})),
            Command::Library(request) => library::queue(self.data, request, ctx),
            Command::Folder(request) => request.execute(ctx),
            Command::Media(source, request) => media::queue(self.data, source, request, ctx),
            Command::Episode { intent, id, index } => podcast::episode_play(id, index, intent, ctx),
            Command::Other(op) => return dispatch_domain(op, self.data, ctx),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn host_managed_replacements_cannot_be_disguised_as_append() {
        for op in ["playlist_play", "library_play_all"] {
            for field in ["mode", "play"] {
                let data = json!({field:"last"});
                let err = Request::parse(op, &data).err().unwrap();
                assert_eq!(err.field.as_deref(), Some(field));
            }
        }
    }

    #[test]
    fn episodes_have_one_source_and_no_alternate_target() {
        for data in [
            json!({"mode":"add_all","index":0,"id":"feed"}),
            json!({"mode":"now","play":"other","index":0,"id":"feed"}),
        ] {
            let err = Request::parse("podcast_episode_play", &data).err().unwrap();
            assert_eq!(err.code, ErrorCode::InvalidField);
        }
    }
}
