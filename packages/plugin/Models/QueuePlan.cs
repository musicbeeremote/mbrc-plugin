using System;
using System.Collections.Generic;
using MusicBeePlugin.Ffi;

namespace MusicBeePlugin.Models
{
    public sealed class QueuePlan
    {
        private QueuePlan(QueueType placement, string[] files, string start)
        {
            Placement = placement;
            Files = Array.AsReadOnly(files);
            Start = start;
        }

        public QueueType Placement { get; }
        public IReadOnlyList<string> Files { get; }
        public string Start { get; }

        internal static bool HasSources(string[] sources) =>
            sources != null && sources.Length > 0 &&
            Array.TrueForAll(sources, source => !string.IsNullOrWhiteSpace(source) && !source.Contains("\0"));

        internal static bool TryCreate(NowPlayingQueueParams dto, out QueuePlan plan)
        {
            plan = null;
            var files = dto?.files?.ToArray();
            if (!HasSources(files))
                return false;

            var selected = !string.IsNullOrEmpty(dto.play);
            switch (dto.queue_type)
            {
                case nameof(QueueType.Next) when !selected:
                    plan = new QueuePlan(QueueType.Next, files, null);
                    break;
                case nameof(QueueType.Last) when !selected:
                    plan = new QueuePlan(QueueType.Last, files, null);
                    break;
                case nameof(QueueType.PlayNow) when !selected:
                    plan = new QueuePlan(QueueType.PlayNow, files, files[0]);
                    break;
                case nameof(QueueType.AddAndPlay) when !selected || Array.IndexOf(files, dto.play) >= 0:
                    plan = new QueuePlan(QueueType.AddAndPlay, files, selected ? dto.play : files[0]);
                    break;
                default:
                    return false;
            }

            return true;
        }
    }
}
