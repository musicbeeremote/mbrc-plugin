using System.Linq;
using AwesomeAssertions;
using MusicBeePlugin;
using MusicBeePlugin.Providers;
using Xunit;

namespace MusicBeeRemote.Core.Tests.Providers
{
    /// <summary>
    /// The play-order walk follows <c>NowPlayingList_GetNextIndex</c> from the current track.
    /// With shuffle and repeat all it wraps around forever, and an unbounded walk ran MusicBee
    /// out of memory on every queue read (#307).
    /// </summary>
    public class NowPlayingPlayOrderTests
    {
        private const int TrackCount = 5;
        private const int Current = 2;

        /// <summary>A five-track list playing index 2, whose next index comes from <paramref name="next" />.</summary>
        private static Plugin.MusicBeeApiInterface Queue(Plugin.NowPlayingList_GetNextIndexDelegate next)
        {
            return new Plugin.MusicBeeApiInterface
            {
                NowPlayingList_QueryFiles = _ => true,
                NowPlayingList_GetCurrentIndex = () => Current,
                NowPlayingList_GetListFileUrl = i => i >= 0 && i < TrackCount ? "track" + i + ".mp3" : null,
                NowPlayingList_GetNextIndex = next,
                NowPlayingList_GetFileTags = (int index, Plugin.MetaDataType[] fields, out string[] results) =>
                {
                    results = new string[fields.Length];
                    return true;
                },
            };
        }

        private static Plugin.MusicBeeApiInterface RepeatAll()
        {
            return Queue(offset => (Current + offset) % TrackCount);
        }

        [Fact]
        public void GetNowPlayingListOrder_RepeatAllWraps_ListsEachTrackOnceFromTheCurrent()
        {
            var order = new TrackDataProvider(RepeatAll()).GetNowPlayingListOrder();

            order.positions.Should().Equal(2, 3, 4, 0, 1);
            order.paths.Should().Equal("track2.mp3", "track3.mp3", "track4.mp3", "track0.mp3", "track1.mp3");
        }

        [Fact]
        public void GetNowPlayingListOrder_ShuffleRepeatAllReshuffles_StopsAtTheEndOfTheCycle()
        {
            // As seen live: the rest of this cycle, then a new cycle that opens on the current index.
            var steps = new[] { 3, 4, Current, 0, 4, 1, 3 };
            var api = Queue(offset => steps[(offset - 1) % steps.Length]);

            new TrackDataProvider(api).GetNowPlayingListOrder().positions.Should().Equal(2, 3, 4);
        }

        [Fact]
        public void GetNowPlayingListOrdered_WindowEndingBeforeTheStart_IsEmpty()
        {
            new TrackDataProvider(RepeatAll()).GetNowPlayingListOrdered(-10, 5).Should().BeEmpty();
        }

        [Fact]
        public void GetNowPlayingListOrder_NoRepeat_StopsAtTheEnd()
        {
            var api = Queue(offset => Current + offset < TrackCount ? Current + offset : -1);

            new TrackDataProvider(api).GetNowPlayingListOrder().positions.Should().Equal(2, 3, 4);
        }

        [Fact]
        public void GetNowPlayingListOrder_RepeatOneRepeatsTheCurrent_ListsItOnce()
        {
            var api = Queue(_ => Current);

            new TrackDataProvider(api).GetNowPlayingListOrder().positions.Should().Equal(2);
        }

        [Fact]
        public void GetNowPlayingListOrdered_RepeatAllWithNoLimit_ListsEachTrackOnce()
        {
            var tracks = new TrackDataProvider(RepeatAll()).GetNowPlayingListOrdered(0, 0).ToList();

            tracks.Select(t => t.position).Should().Equal(2, 3, 4, 0, 1);
        }

        [Fact]
        public void GetNowPlayingListOrdered_Window_ReadsOnlyItsSlice()
        {
            var tracks = new TrackDataProvider(RepeatAll()).GetNowPlayingListOrdered(3, 10).ToList();

            tracks.Select(t => t.position).Should().Equal(0, 1);
            tracks.Select(t => t.path).Should().Equal("track0.mp3", "track1.mp3");
        }

        [Fact]
        public void GetNowPlayingListOrdered_Window_StopsWalkingAtItsEnd()
        {
            var steps = 0;
            var api = Queue(offset =>
            {
                steps++;
                return (Current + offset) % TrackCount;
            });

            var tracks = new TrackDataProvider(api).GetNowPlayingListOrdered(1, 2).ToList();

            tracks.Select(t => t.position).Should().Equal(3, 4);
            steps.Should().Be(2);
        }
    }
}
