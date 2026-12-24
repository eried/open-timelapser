/// The photo manager: which photos a press is about, and what it shows.
library;

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/manager.dart';
import 'package:opentimelapser/preview.dart';
import 'package:opentimelapser/session.dart' show num_;

import 'fake.dart';

void main() {
  late FakeEngine e;
  setUp(() => e = FakeEngine());

  Finder photo(int number) => find.bySemanticsLabel(RegExp('^Photo $number,'));

  testWidgets('only photos in the list are decided on', (t) async {
    await begin(t, e);
    await t.tap(find.text('2 to review'));
    await t.pump(const Duration(milliseconds: 300));
    await t.tap(photo(21));
    await t.pump();
    await t.tap(find.text('Leave out'));
    await t.pump();
    // It is gone from the list, and what is done next is not about it.
    expect(photo(21), findsNothing);
    expect(find.text('Leave out'), findsNothing);
    await t.tap(photo(41));
    await t.pump();
    expect(find.text('1 picked'), findsOneWidget);
    await t.tap(find.text('Pick all'));
    await t.pump();
    await t.tap(find.text('Use'));
    await t.pump();
    expect(e.edit['decisions'], {'20': false, '40': true});
  });

  testWidgets('what was picked in one list is not carried into another', (t) async {
    await begin(t, e);
    await t.sendKeyEvent(LogicalKeyboardKey.keyM);
    await t.pump(const Duration(milliseconds: 300));
    await t.tap(photo(21));
    await t.pump();
    await t.tap(find.text('To review 2'));
    await t.pump();
    expect(find.textContaining('picked'), findsNothing);
    await t.tap(find.text('All 100'));
    await t.pump();
    expect(find.textContaining('picked'), findsNothing);
  });

  testWidgets('it opens at the photo that was double-clicked, in windows of any width', (t) async {
    // Each of these is just under a whole number of photos across.
    for (final width in const [1256.0, 1260.0, 1480.0]) {
      await begin(t, e, size: Size(width, 940));
      final at = inLanes(t, 60, 40);
      await t.tapAt(at);
      await t.pump(const Duration(milliseconds: 60));
      await t.tapAt(at);
      await t.pumpAndSettle();
      final seen = t.getRect(find.byType(GridView));
      final tile = find.bySemanticsLabel(RegExp('^Photo 6[01],'));
      expect(tile, findsWidgets, reason: '$width');
      expect(seen.contains(t.getCenter(tile.first)), isTrue, reason: '$width');
      await t.pumpWidget(const SizedBox());
      e = FakeEngine();
    }
  });

  testWidgets('the arrow keys go through the photos listed, and X is about the one they stop at', (t) async {
    e.now = const Status(duration: 3.3, photo: 20, fov: 80, drawn: 1);
    await begin(t, e);
    await t.tap(find.text('2 to review'));
    await t.pump(const Duration(milliseconds: 300));
    await t.sendKeyEvent(LogicalKeyboardKey.arrowRight);
    await t.pump();
    // The playhead gets there in a moment. The key after it does not wait for that.
    expect(e.made('seek_photo').single['f'], 40.0);
    expect(find.text('1 picked'), findsOneWidget);
    await t.sendKeyEvent(LogicalKeyboardKey.keyX);
    await t.pump();
    expect(e.edit['decisions'], {'40': false});
    // It left the list, and the one before it is still found from there.
    await t.sendKeyEvent(LogicalKeyboardKey.arrowLeft);
    await t.pump();
    expect(e.made('seek_photo').last['f'], 20.0);
    // In the list of all, a row down, and the photo stays in sight.
    await t.tap(find.text('All 100'));
    await t.pump();
    for (var i = 0; i < 12; i++) {
      await t.sendKeyEvent(LogicalKeyboardKey.arrowDown);
      await t.pump();
    }
    final last = num_(e.made('seek_photo').last['f']).round();
    expect(last, greaterThan(40));
    final tile = photo(last + 1);
    expect(tile, findsOneWidget);
    expect(t.getRect(find.byType(GridView)).contains(t.getCenter(tile)), isTrue);
    // Elsewhere the arrows step from photo to photo as ever.
    await t.sendKeyEvent(LogicalKeyboardKey.keyM);
    await t.pump(const Duration(milliseconds: 300));
    await t.sendKeyEvent(LogicalKeyboardKey.arrowRight);
    expect(e.made('seek_photo').last['f'], 21.0);
  });

  testWidgets('a photo that is left out can be looked at', (t) async {
    await begin(t, e);
    await t.sendKeyEvent(LogicalKeyboardKey.keyM);
    await t.pump(const Duration(milliseconds: 300));
    String file(ImageProvider p) => p is ResizeImage ? file(p.imageProvider) : (p as FileImage).file.path;
    Finder shown(int i) => find.descendant(of: find.byType(Preview), matching: find.byWidgetPredicate((w) => w is Image && file(w.image).endsWith('p${'$i'.padLeft(5, '0')}.jpg')));
    await t.tap(find.text('Left out 1'));
    await t.pump();
    await t.tap(photo(100));
    await t.pump();
    // The video goes on without it, so the photo itself is laid over the picture.
    expect(shown(99), findsOneWidget);
    expect(find.text('Photo 100, left out'), findsOneWidget);
    // A photo of the video needs none of that.
    await t.tap(find.text('All 100'));
    await t.pump();
    await t.tap(photo(2));
    await t.pump();
    expect(shown(1), findsNothing);
    expect(find.textContaining(', left out'), findsNothing);
    await t.tap(find.text('Left out 1'));
    await t.pump();
    // Gone when the video plays, when the picture is pressed, and when the photo is used again.
    for (final leave in [
      () => t.sendKeyEvent(LogicalKeyboardKey.space),
      () => t.tapAt(t.getCenter(find.byType(Preview))),
      () => t.tap(find.text('Use')),
    ]) {
      await t.tap(photo(100));
      await t.pump();
      expect(shown(99), findsOneWidget);
      await leave();
      await t.pump();
      expect(shown(99), findsNothing);
    }
    // One that was trimmed off is not in the video either.
    e.edit['section'] = [10, 90];
    e.emit({'event': 'edited', 'frames': true});
    await t.pump();
    await t.tap(find.text('All 100'));
    await t.pump();
    await t.tap(photo(3));
    await t.pump();
    expect(shown(2), findsOneWidget);
    expect(find.text('Photo 3, trimmed off'), findsOneWidget);
    await t.tap(find.byTooltip('Back to the video'));
    await t.pump();
    expect(shown(2), findsNothing);
    // So it is when it is opened from the lane.
    await t.sendKeyEvent(LogicalKeyboardKey.keyM);
    (e.edit['decisions'] as Map)['50'] = false;
    e.emit({'event': 'edited', 'frames': true});
    await t.pump(const Duration(milliseconds: 500));
    await t.tapAt(inLanes(t, 50, 40));
    await t.pump(const Duration(milliseconds: 60));
    await t.tapAt(inLanes(t, 50, 40));
    await t.pumpAndSettle();
    expect(find.text('Photo 51, left out'), findsOneWidget);
    expect(shown(50), findsOneWidget);
  });

  testWidgets('photos are not built again and again while the video plays', (t) async {
    await begin(t, e);
    await t.sendKeyEvent(LogicalKeyboardKey.keyM);
    await t.pump(const Duration(milliseconds: 300));
    var built = 0;
    debugOnRebuildDirtyWidget = (el, _) {
      if (el.findAncestorWidgetOfExactType<PhotoManager>() != null && el.widget is! ValueListenableBuilder<int> && el.widget is! DecoratedBox) built++;
    };
    addTearDown(() => debugOnRebuildDirtyWidget = null);
    for (var i = 0; i < 30; i++) {
      e.now = Status(t: i / 60, duration: 3.3, photo: 10 + i / 4, fov: 80, flags: 1, drawn: 2 + i);
      if (i == 0) sessionOf(t).poke();
      await t.pump(const Duration(milliseconds: 16));
    }
    debugOnRebuildDirtyWidget = null;
    expect(built, 0);
    // The mark goes along all the same.
    final mark = find.byWidgetPredicate((w) => w is DecoratedBox && w.position == DecorationPosition.foreground && w.decoration is BoxDecoration && (w.decoration as BoxDecoration).border != null);
    expect(mark, findsOneWidget);
    expect(t.getRect(mark).contains(t.getCenter(photo(18))), isTrue);
    await t.pump(const Duration(seconds: 2));
  });
}
