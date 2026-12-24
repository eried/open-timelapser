import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:opentimelapser/controller.dart';
import 'package:opentimelapser/device.dart';
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/main.dart';
import 'package:opentimelapser/manager.dart';
import 'package:opentimelapser/panels.dart';
import 'package:opentimelapser/point_card.dart';
import 'package:opentimelapser/preview.dart';
import 'package:opentimelapser/session.dart' show num_;
import 'package:opentimelapser/timeline.dart';

import 'fake.dart';

/// The app as it is on a phone, upright and sideways.
void main() {
  late FakeEngine e;
  setUp(() {
    e = FakeEngine();
    onPhone = true;
  });
  tearDown(() => onPhone = false);

  const upright = Size(411, 890), sideways = Size(890, 390), small = Size(360, 640);

  Future<void> start(WidgetTester t, {Size size = upright, bool open = true}) async {
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = size;
    addTearDown(t.view.reset);
    await t.pumpWidget(App(e));
    if (open) {
      e.call('open', {'set': 'a'});
      await t.pump();
      await t.pump(const Duration(seconds: 1));
    }
    e.calls.clear();
  }

  testWidgets('every panel fits, upright and sideways', (t) async {
    for (final size in const [upright, sideways, small]) {
      await start(t, size: size);
      for (final k in PanelKind.values.skip(1)) {
        await t.ensureVisible(find.byIcon(k.icon).last);
        await t.tap(find.descendant(of: find.byType(Editor), matching: find.byIcon(k.icon)).last);
        await t.pump(const Duration(milliseconds: 300));
        final x = t.takeException();
        expect(x, isNull, reason: '$k at $size ${x is FlutterError ? x.toStringDeep() : ''}');
        expect(t.getSize(find.byType(Preview)).height, greaterThan(120), reason: 'the picture at $size');
        expect(t.getSize(find.byType(SidePanel)).height, greaterThan(120), reason: '$k at $size');
      }
      await t.pumpWidget(const SizedBox());
    }
  });

  testWidgets('the lane shown belongs to the open panel', (t) async {
    await start(t);
    TimelineView lanes() => t.widget(find.byType(TimelineView));
    expect((lanes().camera, lanes().speed, lanes().light), (false, false, false));
    await t.tap(find.byIcon(PanelKind.speed.icon));
    await t.pump(const Duration(milliseconds: 300));
    expect((lanes().camera, lanes().speed, lanes().light), (false, true, false));
  });

  testWidgets('lanes have icons, the shape sits beside Play, and Export is an icon', (t) async {
    for (final size in const [upright, small, sideways]) {
      await start(t, size: size);
      Finder inLanes(Finder f) => find.descendant(of: find.byType(TimelineView), matching: f);
      expect(inLanes(find.byIcon(PanelKind.photos.icon)), findsOneWidget);
      expect(inLanes(find.text('Photos')), findsNothing);
      expect(find.text('Export'), findsNothing);
      expect(find.byTooltip('Export'), findsOneWidget);
      expect(find.byTooltip('Shape of the video'), findsOneWidget);
      if (size != sideways) {
        expect(find.descendant(of: find.byType(Transport), matching: find.byTooltip('Shape of the video')), findsOneWidget);
        expect(find.textContaining(' / '), findsOneWidget);
        // The slider takes the row while it is open.
        await t.tap(find.byTooltip('Playback speed'));
        await t.pump();
        expect(t.getSize(find.byType(RateSlider)).width, greaterThan(150));
        expect(find.byTooltip('Shape of the video'), findsNothing);
      }
      expect(t.takeException(), isNull, reason: '$size');
      await t.pumpWidget(const SizedBox());
    }
  });

  testWidgets('the playhead picks the point, and it is changed in the panel, not in a dialog', (t) async {
    e.edit['speed'] = {
      'enabled': true,
      'steps': false,
      'points': [
        {'f': 20.0, 'speed': 1.0},
        {'f': 60.0, 'speed': 2.0},
      ],
    };
    for (final size in const [upright, small, sideways]) {
      await start(t, size: size);
      await t.ensureVisible(find.byIcon(PanelKind.speed.icon).last);
      await t.tap(find.byIcon(PanelKind.speed.icon).last);
      await t.pump(const Duration(milliseconds: 300));
      expect(find.text('Edit the points'), findsNothing);
      // A tap on a point goes there and shows it.
      final v = t.state<TimelineViewState>(find.byType(TimelineView));
      final lane = t.getRect(find.byType(TimelineView));
      // Where the engine will be after it. The app looks again after every command.
      e.now = const Status(duration: 3.3, photo: 20, fov: 80, drawn: 1);
      await t.tapAt(Offset(lane.left + 40 + v.xOf(20), lane.top + 22 + 54 + 25));
      await t.pumpAndSettle();
      expect(e.made('seek_photo').last.values, contains(20.0));
      expect(find.byType(Dialog), findsNothing);
      expect(find.text('1/2'), findsOneWidget);
      expect(find.text('1.0x'), findsWidgets);
      expect(t.getSize(find.byType(PointCard)).height, lessThan(45));
      expect(t.takeException(), isNull, reason: '$size');
      await t.pumpWidget(const SizedBox());
    }
    // Between points one can be added at the playhead.
    e.now = const Status(duration: 3.3, photo: 10, fov: 80, drawn: 1);
    await start(t);
    await t.tap(find.byIcon(PanelKind.speed.icon));
    e.now = const Status(duration: 3.3, photo: 40, fov: 80, drawn: 1);
    e.emit({'event': 'edited'});
    await t.pump(const Duration(milliseconds: 600));
    await t.pump(const Duration(milliseconds: 100));
    Future<void> press(Finder f) async {
      await Scrollable.ensureVisible(t.element(f), alignment: 0.4);
      await t.pump();
      await t.tap(f);
      await t.pump(const Duration(milliseconds: 100));
    }

    // The one that counts there is shown, and the card is as tall as on a point.
    expect(find.text('1/2'), findsOneWidget);
    final tall = t.getSize(find.byType(PointCard)).height;
    // While it plays, nothing in the panel moves or changes.
    e.now = const Status(duration: 3.3, photo: 60, fov: 80, drawn: 1, flags: 1);
    e.emit({'event': 'edited'});
    await t.pump(const Duration(milliseconds: 100));
    await t.pump(const Duration(milliseconds: 100));
    expect(find.text('1/2'), findsOneWidget);
    e.now = const Status(duration: 3.3, photo: 40, fov: 80, drawn: 1);
    await t.pump(const Duration(milliseconds: 100));
    await t.pump(const Duration(milliseconds: 100));
    await press(find.byTooltip('Add a point here'));
    expect(t.getSize(find.byType(PointCard)).height, tall);
    List<Object?> at() => [for (final p in (e.edit['speed'] as Map)['points'] as List) (p as Map)['f']];
    expect(at(), [20.0, 40.0, 60.0]);
    expect(find.text('2/3'), findsOneWidget);
    // The combos: one of the speeds, one typed, the way to the next, another photo, another point.
    Future<void> pick(String combo, String item) async {
      await press(find.byTooltip(combo));
      await t.pumpAndSettle();
      await t.tap(find.text(item).last);
      await t.pumpAndSettle();
    }

    Map<dynamic, dynamic> second() => ((e.edit['speed'] as Map)['points'] as List)[1] as Map;
    await pick('The speed from this point on', '3.0x');
    expect(second()['speed'], 3.0);
    await pick('The speed from this point on', 'Another speed');
    await t.enterText(find.byType(EditableText).last, '0,65');
    await t.tap(find.text('Set'));
    await t.pumpAndSettle();
    expect(second()['speed'], 0.65);
    await pick('How it gets to the next one', 'Jump');
    expect(second()['ease'], 'hold');
    // The photos around it are there as numbers. The same one again changes nothing.
    await press(find.byTooltip('The photo it is on'));
    await t.pumpAndSettle();
    for (final n in ['38', '40', '41', '42', '44']) {
      expect(find.text(n), findsOneWidget, reason: n);
    }
    // The list is at its button, not across the screen.
    final list = t.getRect(find.text('41')), button = t.getRect(find.byTooltip('The photo it is on'));
    expect((list.left - button.left).abs(), lessThan(30));
    final edits = e.made('edit').length;
    await t.tap(find.text('41'));
    await t.pumpAndSettle();
    expect(e.made('edit').length, edits);
    await pick('The photo it is on', '42');
    expect(at(), [20.0, 41.0, 60.0]);
    await pick('Go to another point', '3.  photo 61,  2.0x');
    expect(e.made('seek_photo').last['f'], 60.0);
    expect(find.text('3/3'), findsOneWidget);
    await pick('Go to another point', '2.  photo 42,  0.65x');
    await pick('The photo it is on', 'Another photo');
    await t.enterText(find.byType(EditableText).last, '900');
    await t.tap(find.text('Set'));
    await t.pumpAndSettle();
    expect(at(), [20.0, 59.0, 60.0], reason: 'never past the next point');
    e.now = const Status(duration: 3.3, photo: 59, fov: 80, drawn: 1);
    e.emit({'event': 'edited'});
    await t.pump(const Duration(milliseconds: 600));
    await t.pump(const Duration(milliseconds: 100));
    await pick('Delete', 'Delete this one');
    expect(at(), [20.0, 60.0]);
    await pick('Delete', 'Delete all 2');
    expect(at(), isEmpty);
    expect(find.text('No points yet'), findsOneWidget);
    expect(t.takeException(), isNull);
  });

  testWidgets('what the app is doing is said over the picture, and Play is beside back to the beginning', (t) async {
    for (final size in const [upright, small, sideways]) {
      await start(t, size: size);
      e.emit({'event': 'aligning', 'done': 3, 'total': 60});
      await t.pump(const Duration(milliseconds: 100));
      await t.pump(const Duration(milliseconds: 100));
      expect(find.descendant(of: find.byType(Preview), matching: find.text('Aligning, 3 of 60')), findsOneWidget);
      expect(find.text('Aligning, 3 of 60'), findsOneWidget);
      if (size != sideways) {
        expect(t.getCenter(find.byTooltip('Back to the beginning (Home)')).dx, lessThan(t.getCenter(find.byTooltip('Play (Space)')).dx));
        await t.tap(find.byTooltip('Back to the beginning (Home)'));
        expect(e.made('seek_photo').last['f'], 0.0);
      }
      expect(t.takeException(), isNull, reason: '$size');
      await t.pumpWidget(const SizedBox());
    }
  });

  testWidgets('the playback row fits with a long video, also while recording', (t) async {
    for (final size in const [upright, small]) {
      for (final flags in [0, 3]) {
        e.now = Status(t: 700, duration: 1200, photo: 10, fov: 80, drawn: 1, rate: 0.25, flags: flags);
        await start(t, size: size);
        await t.pump(const Duration(milliseconds: 100));
        expect(find.text('11:40.0 / 20:00.0'), findsOneWidget);
        expect(t.takeException(), isNull, reason: '$size $flags');
        await t.pumpWidget(const SizedBox());
      }
    }
  });

  testWidgets('a length chosen from the menu wins over the one typed', (t) async {
    await start(t);
    await t.tap(find.byIcon(PanelKind.speed.icon));
    await t.pump(const Duration(milliseconds: 300));
    await t.enterText(find.byType(EditableText).first, '2');
    await t.tap(find.byTooltip('Choose a length in seconds'));
    await t.pumpAndSettle();
    await t.tap(find.text('7 seconds'));
    await t.pumpAndSettle();
    expect((e.made('edit').last['patch'] as Map)['pace'], {'length': 7.0});
    expect(t.widget<EditableText>(find.byType(EditableText).first).controller.text, '7.0');
    // Leaving the field does not bring the typed one back.
    FocusManager.instance.primaryFocus?.unfocus();
    await t.pumpAndSettle();
    expect((e.made('edit').last['patch'] as Map)['pace'], {'length': 7.0});
  });

  testWidgets('two fingers zoom the night, and holding a speed point offers to remove it', (t) async {
    e.edit['speed'] = {
      'enabled': true,
      'steps': false,
      'points': [
        {'f': 20.0, 'speed': 1.0},
        {'f': 60.0, 'speed': 1.0},
      ],
    };
    await start(t);
    await t.tap(find.byIcon(PanelKind.speed.icon));
    await t.pump(const Duration(milliseconds: 300));
    final v = t.state<TimelineViewState>(find.byType(TimelineView));
    final lane = t.getRect(find.byType(TimelineView));
    final left = lane.left + 40;
    await t.longPressAt(Offset(left + v.xOf(20), lane.top + 22 + 54 + 25));
    await t.pumpAndSettle();
    await t.tap(find.text('Remove'));
    await t.pumpAndSettle();
    expect([for (final p in e.edit['speed']['points'] as List) p['f']], [60.0]);

    final whole = v.range.value.$2 - v.range.value.$1;
    final a = await t.startGesture(Offset(left + 100, lane.top + 40));
    final b = await t.startGesture(Offset(left + 160, lane.top + 40), pointer: 9);
    await b.moveBy(const Offset(60, 0));
    await t.pump();
    expect(v.range.value.$2 - v.range.value.$1, closeTo(whole / 2, 0.5));
    await a.up();
    await b.up();
    await t.pump(const Duration(milliseconds: 500));
  });

  testWidgets('two fingers leave the playhead where it is, one brings it along', (t) async {
    await start(t);
    final a = await t.startGesture(inLanes(t, 20, 40));
    final b = await t.startGesture(inLanes(t, 40, 40), pointer: 9);
    await b.moveBy(const Offset(60, 0));
    await a.up();
    await b.up();
    await t.pump();
    expect(e.made('seek_photo'), isEmpty);
    await t.tapAt(inLanes(t, 30, 40));
    expect(num_(e.made('seek_photo').single['f']), closeTo(30, 0.6));
    final c = await t.startGesture(inLanes(t, 30, 5));
    await c.moveBy(const Offset(3, 0));
    expect(e.made('seek_photo'), hasLength(1));
    await c.moveBy(const Offset(40, 0));
    expect(e.made('seek_photo'), hasLength(2));
    await c.up();
    await t.pump(const Duration(milliseconds: 500));
  });

  testWidgets('a swipe back from the edge of the screen does not cut off the end', (t) async {
    await start(t);
    final edge = Offset(t.getRect(find.byType(TimelineView)).right - 4, inLanes(t, 0, 40).dy);
    // The system takes the finger away once it is sure of the swipe.
    var g = await t.startGesture(edge);
    await g.moveBy(const Offset(-6, 0));
    await g.cancel();
    expect(e.made('edit'), isEmpty);
    g = await t.startGesture(edge);
    await g.moveBy(const Offset(-60, 0));
    await t.pump(const Duration(milliseconds: 20));
    expect((e.edit['section'] as List).last, lessThan(90));
    await g.cancel();
    expect(e.edit['section'], [0, 100]);
    // Nor does a second finger keep what the first one had begun.
    g = await t.startGesture(edge);
    await g.moveBy(const Offset(-60, 0));
    final h = await t.startGesture(inLanes(t, 40, 40), pointer: 9);
    expect(e.edit['section'], [0, 100]);
    await g.up();
    await h.up();
    await t.pump(const Duration(milliseconds: 500));
  });

  testWidgets('a point moved slowly does not open its menu', (t) async {
    e.edit['speed'] = {
      'enabled': true,
      'steps': false,
      'points': [
        {'f': 20.0, 'speed': 1.0},
        {'f': 60.0, 'speed': 1.0},
      ],
    };
    await start(t);
    await t.tap(find.byIcon(PanelKind.speed.icon));
    await t.pump(const Duration(milliseconds: 300));
    final g = await t.startGesture(inLanes(t, 20, 22 + 54 + 25));
    await g.moveBy(const Offset(12, 0));
    await t.pump(const Duration(milliseconds: 700));
    expect(find.text('Remove'), findsNothing);
    // It is still held.
    await g.moveBy(const Offset(40, 0));
    await g.up();
    await t.pump(const Duration(milliseconds: 300));
    expect(num_(((e.edit['speed'] as Map)['points'] as List).first['f']), closeTo(lanesOf(t).photoAt(lanesOf(t).xOf(20) + 52), 0.6));
    expect(e.made('settle'), hasLength(1));
  });

  testWidgets('Back closes the photo manager, then the project', (t) async {
    await start(t);
    await t.tap(find.text('Photo manager'));
    await t.pump(const Duration(milliseconds: 300));
    expect(find.byType(PhotoManager), findsOneWidget);
    await t.binding.handlePopRoute();
    await t.pump(const Duration(milliseconds: 300));
    expect(find.byType(PhotoManager), findsNothing);
    expect(find.byType(Editor), findsOneWidget);
    await t.binding.handlePopRoute();
    await t.pump(const Duration(milliseconds: 300));
    expect(find.byType(Editor), findsNothing);
  });

  testWidgets('holding photos in the manager picks several', (t) async {
    await start(t);
    await t.tap(find.text('Photo manager'));
    await t.pump(const Duration(milliseconds: 300));
    final photos = find.descendant(of: find.byType(PhotoManager), matching: find.byWidgetPredicate((w) => w is InkWell && w.onLongPress != null));
    await t.longPress(photos.at(0));
    await t.pump();
    await t.longPress(photos.at(3));
    await t.pump();
    expect(find.text('4 picked'), findsOneWidget);
    await t.tap(photos.at(1));
    await t.pump(const Duration(milliseconds: 400));
    expect(find.text('3 picked'), findsOneWidget);
    expect(t.takeException(), isNull);
    // After none, picking begins anew.
    await t.tap(find.text('Pick none'));
    await t.pump();
    await t.longPress(photos.at(4));
    await t.pump();
    expect(find.text('1 picked'), findsOneWidget);
  });

  testWidgets('home shows every way in, the timelapses below, and the remote', (t) async {
    e.projects = [
      {...FakeEngine.set(), 'name': 'First night', 'strip': <String>[], 'thumb': 'none.jpg'},
    ];
    for (final size in const [upright, small, sideways]) {
      await start(t, size: size, open: false);
      expect(find.text('Open folder'), findsOneWidget);
      expect(find.text('Video or Osmo clip'), findsOneWidget);
      // Either the cameras that are there, or how to connect one.
      expect(find.byIcon(Icons.usb), findsWidgets);
      expect(find.text('New'), findsNothing);
      await t.scrollUntilVisible(find.text('First night'), 100, scrollable: find.byType(Scrollable).first);
      expect(t.getTopLeft(find.text('Recent')).dy, lessThan(t.getTopLeft(find.text('First night')).dy));
      expect(t.takeException(), isNull, reason: '$size');
      await t.pumpWidget(const SizedBox());
    }
    await start(t, open: false);
    await t.tap(find.byTooltip('Steer a computer'));
    await t.pumpAndSettle();
    expect(find.byType(ControllerHome), findsOneWidget);
  });

  testWidgets('photos on a card can be copied to the phone', (t) async {
    await start(t, open: false);
    e.emit({
      'event': 'sets',
      'sets': [FakeEngine.set(card: true)],
    });
    await t.pump();
    expect(t.takeException(), isNull);
    await t.tap(find.text('2 April 2026, 22:31'));
    await t.pumpAndSettle();
    expect(find.text('Copy to this phone'), findsOneWidget);
    expect(find.textContaining('computer'), findsNothing);
    expect(t.takeException(), isNull);
  });

  testWidgets('turning the phone aims the view until the move is played', (t) async {
    const hold = EventChannel('opentimelapser/hold');
    t.binding.defaultBinaryMessenger.setMockStreamHandler(hold, MockStreamHandler.inline(onListen: (_, sink) => sink.success([0.0, 0.0, 0.1, 0.99])));
    await start(t);
    await t.tap(find.byIcon(PanelKind.move.icon));
    await t.pump(const Duration(milliseconds: 300));
    await t.tap(find.text('Turn the phone to aim'));
    await t.pump();
    await t.pump();
    expect(e.made('steer').first, {'op': 'steer', 'aim': true});
    expect(e.made('steer').last['q'], [0.0, 0.0, 0.1, 0.99]);
    expect(find.text('Stop turning'), findsOneWidget);
    await t.tap(find.byTooltip('Play (Space)'));
    await t.pump();
    expect(e.made('steer').last, {'op': 'steer', 'aim': false});
    expect(find.text('Turn the phone to aim'), findsOneWidget);
  });

  testWidgets('a controller heard by the window reaches the engine', (t) async {
    await start(t);
    const pad = MethodChannel('opentimelapser/pad');
    await t.binding.defaultBinaryMessenger.handlePlatformMessage(
      pad.name,
      pad.codec.encodeMethodCall(
        const MethodCall('pad', [
          'Pad',
          [1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
          5,
        ]),
      ),
      (_) {},
    );
    final (name, axes, held) = e.pads.single;
    expect((name, axes.first, axes.length, held), ('Pad', 1.0, 6, 5));
  });
}
