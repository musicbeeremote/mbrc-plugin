using System;
using System.Collections.Generic;
using AwesomeAssertions;
using MusicBeePlugin;
using MusicBeePlugin.Ffi;
using MusicBeePlugin.Ffi.Generated;
using MusicBeePlugin.Providers;
using Xunit;

namespace MusicBeeRemote.Core.Tests.Providers
{
    public class PlaylistChangeTests
    {
        private static PlaylistFilesParams Change() => new PlaylistFilesParams
        {
            url = "test.mbp",
            expected_kind = "Mbp",
            expected_paths = new List<string> { "a", "b", "a" },
            files = new List<string>()
        };

        private static Plugin.MusicBeeApiInterface Host(params string[] paths) => new Plugin.MusicBeeApiInterface
        {
            Playlist_GetType = url => Plugin.PlaylistFormat.Mbp,
            Playlist_GetName = url => "test",
            Playlist_QueryFilesEx = (string url, out string[] files) =>
            {
                files = paths;
                return paths != null;
            }
        };

        [Theory]
        [InlineData(CommandType.PlaylistAppend)]
        [InlineData(CommandType.PlaylistSetFiles)]
        [InlineData(CommandType.PlaylistDelete)]
        public void ReorderedDuplicatesPreventWrites(CommandType operation)
        {
            var change = Change();
            if (operation == CommandType.PlaylistAppend)
                change.files.Add("c");
            var provider = new PlaylistDataProvider(Host("a", "a", "b"));
            provider.ApplyPlaylistChange(operation, change).Should().Be(CommandOutcome.StalePlaylist);
        }

        [Fact]
        public void ChangedFormatPreventsDeletion()
        {
            var change = Change();
            change.expected_kind = "Auto";
            new PlaylistDataProvider(Host("a", "b", "a")).ApplyPlaylistChange(CommandType.PlaylistDelete, change)
                .Should().Be(CommandOutcome.StalePlaylist);
        }

        [Fact]
        public void FailedReadCannotAuthorizeAnEmptyReplacement()
        {
            var provider = new PlaylistDataProvider(Host(null));
            var change = Change();
            change.expected_paths.Clear();
            Action read = () => provider.GetPlaylistFiles(change.url);
            read.Should().Throw<InvalidOperationException>();
            provider.ApplyPlaylistChange(CommandType.PlaylistSetFiles, change).Should().Be(CommandOutcome.Refused);
        }

        [Fact]
        public void MissingFilesCannotClearAPlaylist()
        {
            var change = Change();
            change.files = null;
            new PlaylistDataProvider(Host("a", "b", "a")).ApplyPlaylistChange(CommandType.PlaylistSetFiles, change)
                .Should().Be(CommandOutcome.Refused);
        }

        [Fact]
        public void ExplicitEmptyReplacementClearsOnce()
        {
            var api = Host("a", "b", "a");
            var calls = 0;
            api.Playlist_SetFiles = (url, files) =>
            {
                calls++;
                files.Should().BeEmpty();
                return true;
            };
            new PlaylistDataProvider(api).ApplyPlaylistChange(CommandType.PlaylistSetFiles, Change())
                .Should().Be(CommandOutcome.Applied);
            calls.Should().Be(1);
        }

        [Fact]
        public void EmptyPlaylistAcceptsAnAppend()
        {
            var change = Change();
            change.expected_paths.Clear();
            change.files.Add("a");
            var api = Host();
            api.Playlist_AppendFiles = (url, files) => files.Length == 1 && files[0] == "a";
            new PlaylistDataProvider(api).ApplyPlaylistChange(CommandType.PlaylistAppend, change)
                .Should().Be(CommandOutcome.Applied);
        }
    }
}
