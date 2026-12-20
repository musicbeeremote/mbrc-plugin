using System.Collections.Generic;
using AwesomeAssertions;
using MusicBeePlugin;
using MusicBeePlugin.Ffi;
using MusicBeePlugin.Ffi.Generated;
using MusicBeePlugin.Models;
using MusicBeePlugin.Providers;
using Xunit;

namespace MusicBeeRemote.Core.Tests.Providers
{
    public class QueuePlanTests
    {
        private static NowPlayingQueueParams Request(string mode, string play, params string[] files) =>
            new NowPlayingQueueParams { queue_type = mode, play = play, files = new List<string>(files) };

        [Theory]
        [InlineData("Next", "a")]
        [InlineData("Last", "a")]
        [InlineData("PlayNow", "a")]
        [InlineData("AddAndPlay", "missing")]
        [InlineData("AddAndPlay", "A")]
        [InlineData("Unknown", null)]
        [InlineData("1", null)]
        [InlineData(null, null)]
        public void InvalidPlacementCannotReachMusicBee(string mode, string play)
        {
            QueuePlan.TryCreate(Request(mode, play, "a", "b"), out _).Should().BeFalse();
        }

        [Fact]
        public void UnusableSourcesCannotCreateAPlan()
        {
            QueuePlan.TryCreate(null, out _).Should().BeFalse();
            QueuePlan.TryCreate(Request("Next", null), out _).Should().BeFalse();
            foreach (var bad in new[] { null, "", " ", "track\0other" })
                QueuePlan.TryCreate(Request("PlayNow", null, "a", bad), out _).Should().BeFalse();
        }

        [Theory]
        [InlineData("clear", CommandOutcome.Refused, "clear")]
        [InlineData("add", CommandOutcome.QueueUncertain, "clear,add")]
        [InlineData("play", CommandOutcome.QueueUncertain, "clear,add,play")]
        [InlineData("", CommandOutcome.Applied, "clear,add,play")]
        public void ReplacementStopsAtFirstFailure(string fail, CommandOutcome expected, string sequence)
        {
            var calls = new List<string>();
            bool Step(string action)
            {
                calls.Add(action);
                return action != fail;
            }

            var api = new Plugin.MusicBeeApiInterface
            {
                NowPlayingList_Clear = () => Step("clear"),
                NowPlayingList_QueueFilesLast = files =>
                {
                    files.Should().Equal("a", "b", "a");
                    return Step("add");
                },
                NowPlayingList_PlayNow = src =>
                {
                    src.Should().Be("b");
                    return Step("play");
                },
            };
            var dto = Request("AddAndPlay", "b", "a", "b", "a");
            QueuePlan.TryCreate(dto, out var plan).Should().BeTrue();
            dto.files.Clear();
            new PlaylistDataProvider(api).QueueFiles(plan).Should().Be(expected);
            string.Join(",", calls).Should().Be(sequence);
        }

        [Theory]
        [InlineData("Next")]
        [InlineData("Last")]
        public void FailedBatchMayHaveAddedSomeTracks(string mode)
        {
            var api = new Plugin.MusicBeeApiInterface
            {
                NowPlayingList_QueueFilesLast = files => false,
                NowPlayingList_QueueFilesNext = files => false,
            };
            var provider = new PlaylistDataProvider(api);
            QueuePlan.TryCreate(Request(mode, null, "a"), out var single).Should().BeTrue();
            QueuePlan.TryCreate(Request(mode, null, "a", "b"), out var batch).Should().BeTrue();
            provider.QueueFiles(single).Should().Be(CommandOutcome.Refused);
            provider.QueueFiles(batch).Should().Be(CommandOutcome.QueueUncertain);
        }

        [Theory]
        [InlineData("query", CommandOutcome.Refused, "query")]
        [InlineData("empty", CommandOutcome.Refused, "query")]
        [InlineData("dj", CommandOutcome.QueueUncertain, "query,dj")]
        [InlineData("shuffle", CommandOutcome.QueueUncertain, "query,dj,shuffle")]
        [InlineData("clear", CommandOutcome.QueueUncertain, "query,dj,shuffle,clear")]
        [InlineData("add", CommandOutcome.QueueUncertain, "query,dj,shuffle,clear,add")]
        [InlineData("play", CommandOutcome.QueueUncertain, "query,dj,shuffle,clear,add,play")]
        [InlineData("", CommandOutcome.Applied, "query,dj,shuffle,clear,add,play")]
        public void PlayAllChecksTheLibraryBeforeChangingModesOrQueue(string fail, CommandOutcome expected, string sequence)
        {
            var calls = new List<string>();
            bool Step(string action)
            {
                calls.Add(action);
                return action != fail;
            }

            var api = new Plugin.MusicBeeApiInterface
            {
                Library_QueryFilesEx = (string query, out string[] files) =>
                {
                    files = fail == "empty" ? System.Array.Empty<string>() : new[] { "a" };
                    return Step("query");
                },
                Player_GetAutoDjEnabled = () => true,
                Player_EndAutoDj = () => Step("dj"),
                Player_GetShuffle = () => true,
                Player_SetShuffle = value => Step("shuffle"),
                NowPlayingList_Clear = () => Step("clear"),
                NowPlayingList_QueueFilesNext = files => Step("add"),
                Player_PlayNextTrack = () => Step("play"),
            };
            new PlaylistDataProvider(api).PlayAllLibrary().Should().Be(expected);
            string.Join(",", calls).Should().Be(sequence);
        }

        [Theory]
        [InlineData(true, CommandOutcome.Applied)]
        [InlineData(false, CommandOutcome.QueueUncertain)]
        public void HostManagedReplacementsReportThePlaybackResult(bool accepted, CommandOutcome expected)
        {
            bool Select(string query, out string[] files)
            {
                files = new[] { "a" };
                return true;
            }

            var api = new Plugin.MusicBeeApiInterface
            {
                Playlist_QueryFilesEx = Select,
                Playlist_PlayNow = id => accepted,
                Library_QueryFilesEx = Select,
                NowPlayingList_PlayLibraryShuffled = () => accepted,
            };
            var provider = new PlaylistDataProvider(api);
            provider.PlayPlaylist("list").Should().Be(expected);
            provider.PlayAllLibrary(true).Should().Be(expected);
        }

        [Fact]
        public void EmptyPlaylistDoesNotReplaceTheQueue()
        {
            var api = new Plugin.MusicBeeApiInterface
            {
                Playlist_QueryFilesEx = (string id, out string[] files) =>
                {
                    files = System.Array.Empty<string>();
                    return true;
                },
            };
            new PlaylistDataProvider(api).PlayPlaylist("empty").Should().Be(CommandOutcome.Refused);
        }
    }
}
