/// On a phone, what a setting changes is in sight while it is changed.
library;

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:opentimelapser/device.dart';
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/main.dart';
import 'package:opentimelapser/panels.dart';
import 'package:opentimelapser/song_view.dart';
import 'package:opentimelapser/style.dart';
import 'package:opentimelapser/timeline.dart';

import 'fake.dart';

void main() {
  late FakeEngine e;
  setUp(() {
    e = FakeEngine();
    onPhone = true;
    e.now = const Status(duration: 12, photo: 30, t: 4, fov: 80, drawn: 1);
    e.more = {'duration': 12.0};
    e.edit['music'] = {
      ...e.edit['music'] as Json,
      'path': '/music/song.mp3',
      'follow': true,
      'beats': [for (var i = 0; i < 40; i++) 0.5 * i],
      'loud': List.filled(400, 0.5),
      'wave': List.filled(800, 0.3),
      'rise': [for (var i = 0; i < 800; i++) i % 10 == 0 ? 0.8 : 0.1],
    };
  });
  tearDown(() => onPhone = false);

  Future<void> open(WidgetTester t, PanelKind k, [Size size = const Size(411, 890)]) async {
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = size;
    addTearDown(t.view.reset);
    await t.pumpWidget(App(e));
    e.call('open', {'set': 'a'});
    await t.pump();
    await t.pump(const Duration(seconds: 1));
    final icon = find.descendant(of: find.byType(Editor), matching: find.byIcon(k.icon)).last;
    // Photos is open from the start.
    if (k == PanelKind.photos) return;
    await t.ensureVisible(icon);
    await t.tap(icon);
    await t.pump(const Duration(milliseconds: 300));
  }

  Future<void> to(WidgetTester t, Finder f) async {
    final list = find.descendant(of: find.byType(SidePanel), matching: find.byType(Scrollable)).first;
    await t.scrollUntilVisible(f, 80, scrollable: list);
    await Scrollable.ensureVisible(t.element(f), alignment: 0.5);
    await t.pump();
    await t.pump();
  }

  Finder dial(String label) => find.byWidgetPredicate((w) => w is SpokenSlider && w.label == label);

  testWidgets('the song and its speed stay in sight while its settings are changed', (t) async {
    for (final size in const [Size(411, 890), Size(360, 640), Size(890, 390)]) {
      await open(t, PanelKind.speed, size);
      expect(find.byType(SongView), findsNothing, reason: 'the length comes first');
      final tall = t.getSize(find.byType(TimelineView)).height;
      await to(t, dial('Speeds up in'));
      expect(find.byType(SongView), findsOneWidget, reason: '$size');
      // It takes the place of the lanes, so nothing jumps.
      expect(t.getSize(find.byType(SongView)).height, tall);
      expect(t.getRect(find.byType(SongView)).overlaps(t.getRect(find.byType(SidePanel))), isFalse);
      final v = t.state<SongViewState>(find.byType(SongView));
      final was = v.from;
      double top() => v.speed.nonNulls.reduce((a, b) => a > b ? a : b);
      expect(top(), 5);
      final fast = dial('Speed on the beat');
      await to(t, fast);
      await t.drag(fast, Offset(t.getSize(fast).width * 0.35, 0));
      await t.pump();
      expect(top(), greaterThan(6));
      expect(v.from, was, reason: 'before and after are seen at the same place');
      expect(t.takeException(), isNull, reason: '$size');
      // Back at the top, the lanes are there again.
      await t.drag(find.byType(SidePanel), const Offset(0, 4000));
      await t.pumpAndSettle();
      expect(find.byType(SongView), findsNothing);
      await t.pumpWidget(const SizedBox());
      ((e.edit['music'] as Json)['beat'] as Json)['fast'] = 5.0;
    }
  });

  testWidgets('a speed that is not applied yet is shown as well', (t) async {
    (e.edit['music'] as Json)['follow'] = false;
    await open(t, PanelKind.speed);
    await to(t, dial('Speeds up in'));
    final v = t.state<SongViewState>(find.byType(SongView));
    expect(v.speed.nonNulls.toSet(), {1.0});
    expect(v.asked.nonNulls.toSet(), {0.5, 5.0});
  });

  testWidgets('dragging the song goes through it, and two fingers show more or less', (t) async {
    await open(t, PanelKind.speed);
    await to(t, dial('Speeds up in'));
    final view = find.byType(SongView);
    e.calls.clear();
    await t.drag(view, const Offset(-120, 0));
    await t.pump();
    expect(e.made('seek').last['t'] as double, greaterThan(4));
    final v = t.state<SongViewState>(view);
    final was = v.span;
    final at = t.getCenter(view);
    final (a, b) = (await t.startGesture(at - const Offset(30, 0), pointer: 7), await t.startGesture(at + const Offset(30, 0), pointer: 8));
    await a.moveBy(const Offset(-60, 0));
    await b.moveBy(const Offset(60, 0));
    await t.pump();
    await a.up();
    await b.up();
    expect(v.span, lessThan(was));
    await t.pump(const Duration(seconds: 1));
  });

  testWidgets('Steady shows how the photos are turned, as long as they are', (t) async {
    await open(t, PanelKind.steady);
    TimelineView lanes() => t.widget(find.byType(TimelineView));
    expect(lanes().steady, isTrue);
    await t.tap(find.text('Line up the photos'));
    await t.pump(const Duration(milliseconds: 100));
    expect(lanes().steady, isFalse);
    expect(t.takeException(), isNull);
  });

  testWidgets('the keyboard leaves the picture and the field', (t) async {
    await open(t, PanelKind.overlay);
    final field = find.widgetWithText(TextField, 'Place');
    await to(t, field);
    await t.showKeyboard(field);
    t.view.viewInsets = const FakeViewPadding(bottom: 330);
    await t.pump();
    await t.pump(const Duration(milliseconds: 300));
    expect(find.byType(TimelineView).hitTestable(), findsNothing);
    t.testTextInput.enterText('Tromsø');
    await t.pump();
    expect((e.edit['fx'] as Map)['place'], 'Tromsø');
    expect(t.getSize(find.byType(SidePanel)).height, greaterThan(200));
    expect(t.takeException(), isNull);
  });

  testWidgets('another way between photos is seen at once, and a gap can be gone to', (t) async {
    e.more = {
      'gaps': [
        {'at': 9, 'len': 3, 'filled': true},
        {'at': 50, 'len': 1, 'filled': true},
      ],
    };
    await open(t, PanelKind.photos);
    await to(t, find.text('Show a gap'));
    e.calls.clear();
    await t.tap(find.text('Show a gap'));
    expect(e.made('seek_photo').last['f'], 51.0);
    await to(t, find.text('Flow'));
    await t.tap(find.text('Flow'));
    expect(e.made('seek_photo').last['f'], 30.5);
    await t.pump(const Duration(seconds: 1));
  });

  test('the room for speeds changes in large steps only', () {
    expect(speedRoom([0.5, 8]), (-3.0, 3.0));
    expect(speedRoom([0.5, 9]), speedRoom([1, 50]));
    // What is read back is what was drawn.
    final room = speedRoom([0.05, 20]);
    for (final v in [0.05, 0.5, 1.0, 20.0, 50.0]) {
      expect(TimelineViewState.speedOf(50, TimelineViewState.speedTop(50, v, room), room), closeTo(v, v * 0.06));
    }
  });
}
