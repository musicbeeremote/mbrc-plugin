# Album metadata decisions for V6

The 2.0.0 orders use existing library scan data. The album key remains the album artist and title, falling back to track artist. Releases sharing both fields still form one album. A year or a custom field cannot safely split that identity without corresponding changes to browsing, artwork and queue selection.

## Additional MusicBee fields

The managed API exposes `RatingAlbum`, `SortArtist`, `SortAlbumArtist` and `SortAlbum`. The current track details provider reads the album rating, but the library batch in `LibraryDataProvider` does not cache these four values. A future query could request them with the other file tags. Verify values against MusicBee first, including albums with no rating and compilations. Keep sort tags separate from display text and grouping keys. A track rating cannot stand in for an album average.

## Release type

The existing `tag_fields` catalog supplies user-facing names and stable custom keys. A user could select a key per installation. This would require a setting, a batch read and cache invalidation when the selection changes. No custom slot has a universal meaning.

* For ordering, a missing value would sort last. Multiple types and conflicting tracks need a defined precedence before an album has one sortable value.
* For grouping, placing one release in multiple groups changes counts and page membership. Keep the existing album identity until clients support that presentation.
* For filtering, a set of normalized values could support membership without choosing a primary type. Missing values would match only an explicit unknown filter. Verify multi-value parsing against the selected field before exposing this.

Defer these options, artist counts and arbitrary multi-field sorting. The API inventory is based on the checked-in interface. Live tag availability and MusicBee ordering still require comparison on a disposable Windows library.
