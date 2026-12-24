/// The lanes under the picture: what a press, a drag and a wheel do there.
library;

import 'package:flutter/gestures.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/session.dart' show num_;
import 'package:opentimelapser/timeline.dart';

import 'fake.dart';

void main() {
  late FakeEngine e;
  setUp(() => e = FakeEngine());

  Json take(double from, double to) => {'id': 1, 'name': 'Take 1', 'enabled': true, 'smoothing': 12.0, 'use_speed': false, 'from': from, 'to': to, 'speed': 1.0};

  testWidgets('the playhead can be dragged away from the first photo', (t) async {
    await begin(t, e);
    await t.dragFrom(inLanes(t, 0, 5), const Offset(400, 0), touchSlopX: 0);
    await t.pump();
    expect(e.edit['section'], [0, 100]);
    expect(num_(e.made('seek_photo').last['f']), closeTo(29, 1));
    // The handles are where they are drawn, in the Photos lane.
    await t.dragFrom(inLanes(t, 0, 40), const Offset(400, 0), touchSlopX: 0);
    await t.pump();
    expect((e.edit['section'] as List).first, closeTo(29, 1));
    await t.pump(const Duration(seconds: 1));
  });

  testWidgets('a press on a handle that hardly moves trims nothing', (t) async {
    await begin(t, e);
    final g = await t.startGesture(inLanes(t, 99.4, 40), kind: PointerDeviceKind.mouse);
    await g.moveBy(const Offset(-2, 0));
    await g.up();
    await t.pump(const Duration(seconds: 1));
    expect(e.made('edit'), isEmpty);
  });

  testWidgets('a recorded move slides as far as the mouse', (t) async {
    (e.edit['takes'] as List).add(take(10, 40));
    // As with the real engine, what a step did is heard after the next one.
    e.late = const Duration(milliseconds: 20);
    await begin(t, e);
    sessionOf(t).selectedTake = 1;
    final from = inLanes(t, 20, 22.0 + 54 + 10);
    final by = (inLanes(t, 60, 0).dx - inLanes(t, 20, 0).dx) / 20;
    final g = await t.startGesture(from, kind: PointerDeviceKind.mouse);
    for (var i = 0; i < 20; i++) {
      await g.moveBy(Offset(by, 0));
      await t.pump(const Duration(milliseconds: 16));
    }
    await g.up();
    await t.pump(const Duration(milliseconds: 100));
    expect(num_((e.made('take').last['adjust'] as Json)['shift']), closeTo(40, 1));
    expect(num_((e.edit['takes'] as List).single['from']), closeTo(50, 1));
    expect(e.made('settle'), hasLength(1));
    // Its end is trimmed the same way, and stays where the mouse is.
    final end = await t.startGesture(inLanes(t, 80, 22.0 + 54 + 30), kind: PointerDeviceKind.mouse);
    for (var i = 0; i < 10; i++) {
      await end.moveBy(Offset(-by, 0));
      await t.pump(const Duration(milliseconds: 16));
    }
    await end.up();
    await t.pump(const Duration(milliseconds: 100));
    expect(num_((e.edit['takes'] as List).single['to']), closeTo(60, 1));
  });

  testWidgets('two fingers on a trackpad zoom and slide the night', (t) async {
    await begin(t, e);
    final v = lanesOf(t);
    final at = inLanes(t, 30, 40);
    double span() => v.range.value.$2 - v.range.value.$1;
    final p = TestPointer(5, PointerDeviceKind.trackpad);
    await t.sendEventToBinding(p.panZoomStart(at));
    await t.sendEventToBinding(p.panZoomUpdate(at, scale: 2));
    await t.sendEventToBinding(p.panZoomEnd());
    expect(span(), closeTo(50, 0.01));
    // Around where the fingers are.
    expect(v.photoAt(at.dx - t.getRect(find.byType(TimelineView)).left - 94), closeTo(30, 0.1));
    final a = v.range.value.$1;
    await t.sendEventToBinding(p.panZoomStart(at));
    await t.sendEventToBinding(p.panZoomUpdate(at, pan: const Offset(-60, 3)));
    await t.sendEventToBinding(p.panZoomUpdate(at, pan: const Offset(-100, 5)));
    await t.sendEventToBinding(p.panZoomEnd());
    expect(v.range.value.$1 - a, closeTo(100 / (1480 - 94) * 50, 0.01));
    expect(span(), closeTo(50, 0.01));
    // Up and down is what a wheel does.
    await t.sendEventToBinding(p.panZoomStart(at));
    await t.sendEventToBinding(p.panZoomUpdate(at, pan: const Offset(0, 200)));
    await t.sendEventToBinding(p.panZoomEnd());
    expect(span(), lessThan(40));
    expect(e.made('seek_photo'), isEmpty);
    await t.pump();
  });

  testWidgets('zoomed in, the lanes go along with the playhead', (t) async {
    await begin(t, e);
    final v = lanesOf(t);
    Future<void> to(double photo, {bool playing = false}) async {
      e.now = Status(duration: 3.3, photo: photo, fov: 80, flags: playing ? 1 : 0, drawn: e.now.drawn + 1);
      sessionOf(t).poke();
      await t.pump(const Duration(milliseconds: 16));
    }

    bool seen(double f) => v.range.value.$1 <= f && f <= v.range.value.$2;
    v.range.value = (0, 20);
    await to(19.5, playing: true);
    expect(v.range.value, (0, 20));
    // A page further, with nearly all of it still to come.
    await to(20.5, playing: true);
    expect(v.range.value.$1, closeTo(19.5, 0.01));
    // Who looks elsewhere while it plays is left alone.
    v.range.value = (60, 80);
    await to(21, playing: true);
    expect(v.range.value, (60.0, 80.0));
    // One step beside what is shown moves the lanes no further than needed.
    await to(81);
    expect(seen(81), isTrue);
    expect(v.range.value.$1, closeTo(61.6, 0.01));
    await to(40);
    expect(seen(40), isTrue);
    expect(v.range.value.$1, closeTo(39.4, 0.01));
    // Pressing Play brings it back into sight.
    v.range.value = (0, 20);
    await to(40, playing: true);
    expect(seen(40), isTrue);
    await to(40);
    await t.pump(const Duration(seconds: 1));
  });

  test('a turn past straight behind has no leap in the lane', () {
    expect(unturned([170, 185, 190, -170, -165]), [170, 185, 190, 190, 195]);
    expect(unturned([-170, 170, 10, 0]), [-170, -190, -350, -360]);
    expect(unturned([]), isEmpty);
  });

  testWidgets('a point that is moved keeps its curve, and ends where the mouse does', (t) async {
    e.edit['speed'] = {
      'enabled': true,
      'steps': false,
      'points': [
        {'f': 20.0, 'speed': 1.0, 'ease': 'hold'},
        {'f': 70.0, 'speed': 1.0},
      ],
    };
    e.late = const Duration(milliseconds: 20);
    await begin(t, e);
    final y = 22.0 + 54 + 46 + TimelineViewState.speedTop(50, 1);
    final by = (inLanes(t, 40, 0).dx - inLanes(t, 20, 0).dx) / 10;
    final g = await t.startGesture(inLanes(t, 20, y), kind: PointerDeviceKind.mouse);
    for (var i = 0; i < 10; i++) {
      await g.moveBy(Offset(by, 0));
      if (i.isOdd) await t.pump(const Duration(milliseconds: 16));
    }
    await g.up();
    await t.pump(const Duration(milliseconds: 100));
    final p = ((e.edit['speed'] as Map)['points'] as List).first as Map;
    expect(num_(p['f']), closeTo(40, 0.6));
    expect(p['ease'], 'hold');
  });
}
