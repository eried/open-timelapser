import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/main.dart';
import 'package:opentimelapser/panels.dart';
import 'package:opentimelapser/preview.dart';
import 'package:opentimelapser/style.dart';
import 'package:opentimelapser/timeline.dart';

import 'fake.dart';

void main() {
  late FakeEngine e;
  setUp(() => e = FakeEngine());

  Future<void> start(WidgetTester t, {Size size = const Size(1480, 940), bool open = true}) async {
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

  Future<void> panel(WidgetTester t, PanelKind k) async {
    await t.tap(find.descendant(of: find.byType(Editor), matching: find.byIcon(k.icon)).last);
    await t.pump(const Duration(milliseconds: 300));
  }

  testWidgets('lists what it finds and opens it', (t) async {
    await start(t, open: false);
    e.emit({
      'event': 'sets',
      'sets': [FakeEngine.set(card: true)],
    });
    await t.pump();
    expect(find.text('1 timelapse found'), findsOneWidget);
    expect(find.textContaining('100 photos over 16 min, one every 10 s'), findsOneWidget);
    expect(find.textContaining('Copies 1.5 GB'), findsOneWidget);
    await t.tap(find.text('2 April 2026, 22:31'));
    await t.pump();
    expect(e.made('open').single['set'], 'a');
    expect(find.byType(TimelineView), findsOneWidget);
  });

  testWidgets('an empty folder says what to try', (t) async {
    await start(t, open: false);
    e.emit({'event': 'sets', 'sets': <dynamic>[]});
    await t.pump();
    expect(find.text('No timelapses here'), findsOneWidget);
  });

  testWidgets('review: keep one, leave one out', (t) async {
    await start(t);
    expect(find.text('2 to review'), findsOneWidget);
    expect(find.text('Brighter than its neighbours by 30%'), findsNWidgets(2));
    await t.tap(find.bySemanticsLabel('Keep').first);
    await t.tap(find.bySemanticsLabel('Leave out').last);
    expect(e.edit['decisions'], {'20': true, '40': false});
    expect(find.text('Black photo'), findsOneWidget);
  });

  testWidgets('X leaves out the photo under the playhead', (t) async {
    await start(t);
    await t.sendKeyEvent(LogicalKeyboardKey.keyX);
    expect(e.edit['decisions'], {'10': false});
  });

  testWidgets('keys play, record and undo', (t) async {
    await start(t);
    await t.sendKeyEvent(LogicalKeyboardKey.space);
    expect(e.made('play').single['on'], true);
    await t.sendKeyEvent(LogicalKeyboardKey.keyR);
    expect(e.made('record').single['on'], true);
    await t.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await t.sendKeyEvent(LogicalKeyboardKey.keyZ);
    await t.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    expect(e.made('undo'), hasLength(1));
  });

  testWidgets('typing a place does not trigger shortcuts', (t) async {
    await start(t);
    await panel(t, PanelKind.effects);
    await t.tap(find.byType(TextField));
    await t.pump();
    await t.sendKeyEvent(LogicalKeyboardKey.keyX);
    await t.sendKeyEvent(LogicalKeyboardKey.space);
    await t.enterText(find.byType(TextField), 'Abisko');
    expect((e.edit['fx'] as Map)['place'], 'Abisko');
    expect(e.made('play'), isEmpty);
    expect(e.edit['decisions'], isEmpty);
  });

  testWidgets('dragging the picture turns the view and keeps it as the framing', (t) async {
    await start(t);
    await t.drag(find.byType(Preview), const Offset(-100, 0), touchSlopX: 0);
    final look = e.made('look').lastWhere((c) => c['yaw'] != null);
    expect(look['yaw'] as double, greaterThan(5));
    expect((look['pitch'] as double), closeTo(0, 0.5));
    expect((e.edit['view'] as Map)['yaw'], look['yaw']);
  });

  testWidgets('looking around during a move offers to keep it, and does not change the view', (t) async {
    (e.edit['takes'] as List).add({'id': 1, 'name': 'Take 1', 'enabled': true, 'smoothing': 12.0, 'use_speed': false, 'from': 5.0, 'to': 60.0, 'speed': 0.5});
    await start(t);
    await t.drag(find.byType(Preview), const Offset(-100, 0), touchSlopX: 0);
    await t.pump(const Duration(milliseconds: 50));
    await t.pump(const Duration(milliseconds: 50));
    expect((e.edit['view'] as Map)['yaw'], 0.0);
    await t.tap(find.text('Keep this framing here'));
    expect(e.made('key_here'), hasLength(1));
  });

  testWidgets('a take: recorded speed is off and can be switched on', (t) async {
    (e.edit['takes'] as List).add({'id': 7, 'name': 'Take 1', 'enabled': true, 'smoothing': 12.0, 'use_speed': false, 'from': 5.0, 'to': 60.0, 'speed': 0.5});
    await start(t);
    await panel(t, PanelKind.move);
    expect(find.text('Recorded at about 0.50x'), findsOneWidget);
    await t.tap(find.text('Use the recorded speed'));
    expect(e.made('take').single, {'op': 'take', 'id': 7, 'use_speed': true});
  });

  Offset lane(WidgetTester t, double photo, double y) {
    final r = t.getRect(find.byType(TimelineView));
    final w = r.width - 76;
    return Offset(r.left + 76 + (photo + 0.5) / FakeEngine.n * w, r.top + y);
  }

  testWidgets('timeline: click seeks, handles set the section', (t) async {
    await start(t);
    await t.tapAt(lane(t, 50, 40));
    expect(e.made('seek_photo').last['f'], closeTo(50, 0.6));
    final from = lane(t, -0.5, 40) + const Offset(2, 0);
    await t.dragFrom(from, lane(t, 24.5, 40) - from, touchSlopX: 0);
    expect(e.edit['section'], [25, 100]);
    expect(e.made('settle'), hasLength(1));
    await t.pump(const Duration(seconds: 1));
  });

  testWidgets('timeline: scroll zooms around the mouse', (t) async {
    await start(t);
    final v = t.state<TimelineViewState>(find.byType(TimelineView));
    final at = lane(t, 30, 40);
    final p = TestPointer(1, PointerDeviceKind.mouse)..hover(at);
    await t.sendEventToBinding(p.scroll(const Offset(0, -400)));
    final (a, b) = v.range.value;
    expect(b - a, lessThan(60));
    expect(lane(t, 30, 40).dx - t.getRect(find.byType(TimelineView)).left - 76, closeTo(v.xOf(30), 1));
  });

  testWidgets('speed lane: presets, drag a point, right-click removes it', (t) async {
    await start(t);
    await panel(t, PanelKind.speed);
    await t.tap(find.text('Ramp up'));
    await t.pump();
    List<dynamic> points() => (e.edit['speed'] as Map)['points'] as List;
    expect(points(), hasLength(2));
    expect((points().last as Map)['speed'], 3);
    const top = 22.0 + 54 + 46;
    final end = Offset(lane(t, 99, 0).dx, lane(t, 0, top).dy + TimelineViewState.speedTop(50, 3));
    await t.dragFrom(end, Offset(0, lane(t, 0, top + TimelineViewState.speedTop(50, 1)).dy - end.dy), touchSlopY: 0);
    expect((points().last as Map)['speed'], 1);
    await t.pump();
    final gone = await t.startGesture(Offset(end.dx, lane(t, 0, top + 25).dy), buttons: kSecondaryMouseButton, kind: PointerDeviceKind.mouse);
    await gone.up();
    expect(points(), hasLength(1));
    await t.pump(const Duration(seconds: 1));
  });

  testWidgets('length buttons set the length', (t) async {
    await start(t);
    await panel(t, PanelKind.speed);
    await t.tap(find.text('15 s'));
    expect(e.edit['pace'], {'length': 15});
  });

  testWidgets('every panel opens on desktop and phone sizes', (t) async {
    for (final size in const [Size(1480, 940), Size(1000, 620), Size(412, 915)]) {
      await start(t, size: size);
      for (final k in PanelKind.values.skip(1)) {
        await t.ensureVisible(find.byIcon(k.icon).last);
        await panel(t, k);
        final x = t.takeException();
        expect(x, isNull, reason: '$k at $size ${x is FlutterError ? x.toStringDeep() : ''}');
      }
      await t.pumpWidget(const SizedBox());
    }
  });

  testWidgets('the slider works with arrow keys and tells screen readers its value', (t) async {
    final handle = t.ensureSemantics();
    var v = 0.0;
    await t.pumpWidget(
      MaterialApp(
        home: StatefulBuilder(
          builder: (_, set) => Dial(label: 'Warmth', value: v, min: -1, max: 1, reset: 0, show: (v) => v.toStringAsFixed(2), onChanged: (x) => set(() => v = x)),
        ),
      ),
    );
    final s = find.byType(SpokenSlider);
    expect(
      t.getSemantics(s),
      matchesSemantics(
        label: 'Warmth',
        value: '0.00',
        increasedValue: '0.04',
        decreasedValue: '-0.04',
        isSlider: true,
        hasEnabledState: true,
        isEnabled: true,
        isFocusable: true,
        hasIncreaseAction: true,
        hasDecreaseAction: true,
        hasFocusAction: true,
      ),
    );
    await t.sendKeyEvent(LogicalKeyboardKey.tab);
    await t.sendKeyEvent(LogicalKeyboardKey.arrowRight);
    expect(v, closeTo(0.04, 1e-9));
    handle.dispose();
  });

  testWidgets('export: review hint, start, progress, result', (t) async {
    await start(t);
    await t.tap(find.text('Export'));
    await t.pumpAndSettle();
    expect(find.text('2 photos still wait for review and stay in.'), findsOneWidget);
    await t.tap(find.text('Leave them out'));
    await t.pump();
    expect(find.textContaining('wait for review'), findsNothing);
    await t.tap(find.text('Full 360'));
    await t.pump();
    await t.tap(find.text('Export 2 videos'));
    await t.pump();
    expect(e.made('export').single['presets'], ['vertical', 'full360']);
    e.emit({'event': 'export', 'state': 'running', 'item': 1, 'items': 2, 'done': 30, 'total': 100, 'left': 12.0});
    await t.pump();
    expect(find.textContaining('Video 1 of 2. 30% done, about 12 s left'), findsOneWidget);
    e.emit({
      'event': 'export',
      'state': 'done',
      'item': 1,
      'items': 2,
      'report': {'path': r'C:\v\night vertical.mp4', 'seconds': 3.3, 'took': 2.0, 'bytes': 9000000},
    });
    e.emit({'event': 'export', 'state': 'failed', 'item': 2, 'items': 2, 'message': 'The disk is full.'});
    e.emit({'event': 'export', 'state': 'idle'});
    await t.pump();
    expect(find.text('night vertical.mp4'), findsOneWidget);
    expect(find.text('The disk is full.'), findsOneWidget);
    expect(find.text('Not everything worked'), findsOneWidget);
  });

  testWidgets('engine errors reach the user', (t) async {
    await start(t);
    e.fail = 'The card is full.';
    await t.sendKeyEvent(LogicalKeyboardKey.space);
    await t.pump();
    await t.pump(const Duration(milliseconds: 300));
    expect(find.text('The card is full.'), findsOneWidget);
    await t.pump(const Duration(seconds: 10));
  });

  testWidgets('a pulled card is shown until it is back', (t) async {
    await start(t);
    e.emit({'event': 'card_gone'});
    await t.pump();
    expect(find.textContaining('The card is gone'), findsOneWidget);
    e.emit({'event': 'card_back'});
    await t.pump();
    expect(find.textContaining('The card is gone'), findsNothing);
  });
}
