using AwesomeAssertions;
using MusicBeePlugin;
using MusicBeePlugin.Models;
using MusicBeePlugin.Providers;
using Xunit;

namespace MusicBeeRemote.Core.Tests.Providers
{
    public class GuardedRatingTests
    {
        [Theory]
        [InlineData(false, 0, "first.mp3")]
        [InlineData(true, -1, "first.mp3")]
        [InlineData(true, 0, null)]
        [InlineData(true, 0, "next.mp3")]
        public void RetainedFileUrlCannotAuthorizeAnEditWithoutTheMatchingQueueEntry(bool available, int current, string entry)
        {
            var provider = new TrackDataProvider(new Plugin.MusicBeeApiInterface
            {
                NowPlayingList_QueryFiles = filter => available,
                NowPlayingList_GetCurrentIndex = () => current,
                NowPlayingList_GetListFileUrl = index => entry,
                NowPlaying_GetFileUrl = () => "first.mp3",
            });

            provider.WriteNowPlayingRating("first.mp3", "4").outcome.Should().Be("stale_track");
            provider.WriteNowPlayingLastfm("first.mp3", LastfmStatus.Love).outcome.Should().Be("stale_track");
        }

        [Theory]
        [InlineData(null)]
        [InlineData("next.mp3")]
        public void MissingOrChangedSourceDoesNotTouchTags(string playing)
        {
            var provider = new TrackDataProvider(new Plugin.MusicBeeApiInterface
            {
                NowPlayingList_QueryFiles = filter => true,
                NowPlayingList_GetCurrentIndex = () => 0,
                NowPlayingList_GetListFileUrl = index => "first.mp3",
                NowPlaying_GetFileUrl = () => playing,
            });

            provider.WriteNowPlayingRating("first.mp3", "4").outcome.Should().Be("stale_track");
            provider.WriteNowPlayingLastfm("first.mp3", LastfmStatus.Ban).outcome.Should().Be("stale_track");
        }

        [Theory]
        [InlineData("0", "0")]
        [InlineData("0.5", "0,5")]
        [InlineData("5", "5")]
        [InlineData("3.5", "3")]
        [InlineData("", "")]
        public void RatingCommitAndReadBackStayOnOriginalFile(string value, string stored)
        {
            var playing = "first.mp3";
            var committed = false;
            var provider = new TrackDataProvider(new Plugin.MusicBeeApiInterface
            {
                NowPlayingList_QueryFiles = filter => true,
                NowPlayingList_GetCurrentIndex = () => 0,
                NowPlayingList_GetListFileUrl = index => "first.mp3",
                NowPlaying_GetFileUrl = () => playing,
                Library_SetFileTag = (path, field, tag) =>
                {
                    playing = "next.mp3";
                    path.Should().Be("first.mp3");
                    field.Should().Be(Plugin.MetaDataType.Rating);
                    tag.Replace(',', '.').Should().Be(value);
                    return true;
                },
                Library_CommitTagsToFile = path => committed = path == "first.mp3",
                Player_GetShowRatingTrack = () => true,
                MB_RefreshPanels = () => { },
                Library_GetFileTag = (path, field) => path == "first.mp3" ? stored : "5",
            });

            var result = provider.WriteNowPlayingRating(playing, value);
            committed.Should().BeTrue();
            result.outcome.Should().Be("written");
            result.value.Should().Be(stored);
        }

        [Theory]
        [InlineData(LastfmStatus.Love, "Llfm", "L")]
        [InlineData(LastfmStatus.Ban, "Blfm", "B")]
        [InlineData(LastfmStatus.Normal, "lfm", "")]
        public void LastfmReadsBackTheEditedFileAfterPlaybackAdvances(LastfmStatus status, string command, string stored)
        {
            var playing = "first.mp3";
            var provider = new TrackDataProvider(new Plugin.MusicBeeApiInterface
            {
                NowPlayingList_QueryFiles = filter => true,
                NowPlayingList_GetCurrentIndex = () => 0,
                NowPlayingList_GetListFileUrl = index => "first.mp3",
                NowPlaying_GetFileUrl = () => playing,
                Library_SetFileTag = (path, field, tag) =>
                {
                    playing = "next.mp3";
                    path.Should().Be("first.mp3");
                    field.Should().Be(Plugin.MetaDataType.RatingLove);
                    tag.Should().Be(command);
                    return true;
                },
                Library_GetFileTag = (path, field) =>
                {
                    path.Should().Be("first.mp3");
                    return stored;
                },
            });

            var result = provider.WriteNowPlayingLastfm(playing, status);
            result.outcome.Should().Be("written");
            result.value.Should().Be(status.ToString());
        }

        [Theory]
        [InlineData("x")]
        [InlineData("5.1")]
        [InlineData("3.25")]
        [InlineData(null)]
        public void InvalidRatingDoesNotWriteOrClear(string value)
        {
            var provider = new TrackDataProvider(new Plugin.MusicBeeApiInterface
            {
                NowPlayingList_QueryFiles = filter => true,
                NowPlayingList_GetCurrentIndex = () => 0,
                NowPlayingList_GetListFileUrl = index => "first.mp3",
                NowPlaying_GetFileUrl = () => "first.mp3",
            });

            provider.WriteNowPlayingRating("first.mp3", value).outcome.Should().Be("failed");
        }

        [Fact]
        public void FailedRatingCommitDoesNotReportABombAsWritten()
        {
            var provider = new TrackDataProvider(new Plugin.MusicBeeApiInterface
            {
                NowPlayingList_QueryFiles = filter => true,
                NowPlayingList_GetCurrentIndex = () => 0,
                NowPlayingList_GetListFileUrl = index => "first.mp3",
                NowPlaying_GetFileUrl = () => "first.mp3",
                Library_SetFileTag = (path, field, tag) => true,
                Library_CommitTagsToFile = path => false,
            });

            provider.WriteNowPlayingRating("first.mp3", "0").outcome.Should().Be("failed");
        }

        [Fact]
        public void RefusedEditsDoNotCommitOrReportSuccess()
        {
            var provider = new TrackDataProvider(new Plugin.MusicBeeApiInterface
            {
                NowPlayingList_QueryFiles = filter => true,
                NowPlayingList_GetCurrentIndex = () => 0,
                NowPlayingList_GetListFileUrl = index => "first.mp3",
                NowPlaying_GetFileUrl = () => "first.mp3",
                Library_SetFileTag = (path, field, tag) => false,
            });

            provider.WriteNowPlayingRating("first.mp3", "4").outcome.Should().Be("failed");
            provider.WriteNowPlayingLastfm("first.mp3", LastfmStatus.Love).outcome.Should().Be("failed");
        }
    }
}
