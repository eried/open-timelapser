/// What is sent to the engine and read from it, and what counts as one step for Undo.
library;

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/panels.dart';
import 'package:opentimelapser/preview.dart';
import 'package:opentimelapser/session.dart' show num_;
import 'package:opentimelapser/style.dart';

import 'fake.dart';

void main() {
  late FakeEngine e;
  setUp(() => e = FakeEngine());

  Future<void> panel(WidgetTester t, PanelKind k) async {
    await t.tap(find.descendant(of: find.byType(Editor), matching: find.byIcon(k.icon)).last);
    await t.pump(const Duration(milliseconds: 300));
  }

  testWidgets('however many changes came, a frame reads the project once', (t) async {
    await begin(t, e);
    for (var i = 0; i < 5; i++) {
      e.emit({'event': 'edited', 'frames': i == 2});
    }
    await t.pump();
    expect(e.made('project'), hasLength(1));
    expect(e.made('frames'), hasLength(1));
    // What follows a change is about the project after it, so it does not wait.
    e.calls.clear();
    (e.edit['takes'] as List).add({'id': 4, 'name': 'Take 4', 'enabled': true, 'smoothing': 12.0, 'use_speed': false, 'from': 5.0, 'to': 60.0, 'speed': 0.5});
    e
      ..emit({'event': 'edited', 'frames': false})
      ..emit({'event': 'take'});
    expect(sessionOf(t).selectedTake, 4);
    await t.pump();
    expect(e.made('project'), hasLength(1));
  });

  testWidgets('of the steps of a slider in one frame only the newest is sent', (t) async {
    e.late = const Duration(milliseconds: 5);
    await begin(t, e);
    await panel(t, PanelKind.look);
    e.calls.clear();
    final r = t.getRect(find.byType(SpokenSlider).first);
    final g = await t.startGesture(r.center, kind: PointerDeviceKind.mouse);
    for (var i = 0; i < 40; i++) {
      await g.moveBy(const Offset(2, 0));
      if (i % 8 == 7) await t.pump(const Duration(milliseconds: 16));
    }
    // Five frames, and the first step goes out at once.
    expect(e.made('edit').length, lessThanOrEqualTo(6));
    await g.moveBy(const Offset(4, 0));
    await g.up();
    // The last one is never lost, and it comes before the drag is over.
    final last = [for (final c in e.calls) if (c['op'] == 'edit' || c['op'] == 'settle') c['op']];
    expect(last.last, 'settle');
    final v = num_((e.edit['look'] as Map)['exposure']);
    await t.pump(const Duration(milliseconds: 50));
    expect(num_((e.edit['look'] as Map)['exposure']), v);
    expect(t.widget<SpokenSlider>(find.byType(SpokenSlider).first).value, closeTo(v, 1e-6));
    // Where the handle is, as far as the slider goes.
    final w = t.widget<SpokenSlider>(find.byType(SpokenSlider).first);
    expect((v - w.min) / (w.max - w.min), closeTo((84 + r.width / 2 - 10) / (r.width - 20), 0.01));
  });

  testWidgets('a click on the picture is no edit, each drag is its own step for Undo', (t) async {
    await begin(t, e);
    await t.tap(find.byType(Preview));
    // Nor is one of a hand that shakes a little.
    final g = await t.startGesture(t.getCenter(find.byType(Preview)), kind: PointerDeviceKind.mouse);
    await g.moveBy(const Offset(1, 1));
    await g.up();
    await t.pump();
    expect(e.made('edit'), isEmpty);
    expect(e.made('look').where((c) => c['yaw'] != null), isEmpty);
    for (var i = 1; i <= 2; i++) {
      await t.drag(find.byType(Preview), const Offset(-60, 0), touchSlopX: 0, kind: PointerDeviceKind.mouse);
      expect(e.made('edit'), hasLength(i));
      expect(e.calls.last['op'], 'settle');
    }
  });

  testWidgets('zooming with the keys is one step until they rest', (t) async {
    await begin(t, e);
    for (var i = 0; i < 3; i++) {
      await t.sendKeyEvent(LogicalKeyboardKey.equal);
      await t.pump(const Duration(milliseconds: 200));
    }
    expect(e.made('edit'), hasLength(3));
    expect(e.made('settle'), isEmpty);
    await t.pump(const Duration(milliseconds: 700));
    expect(e.made('settle'), hasLength(1));
  });

  testWidgets('each look, and removing the outline, can be undone by itself', (t) async {
    (e.edit['fx'] as Map)['mount_outline'] = [
      [0.0, 40.0],
      [90.0, 40.0],
      [180.0, 40.0],
    ];
    await begin(t, e);
    await panel(t, PanelKind.look);
    for (final look in looks.keys.skip(1).take(2)) {
      await t.tap(find.text(look));
      await t.pump();
    }
    expect([for (final c in e.made('edit')) c['label']], [null, null]);
    await panel(t, PanelKind.effects);
    await Scrollable.ensureVisible(t.element(find.text('Change the outline')), alignment: 0.3);
    await t.pumpAndSettle();
    await t.tap(find.text('Change the outline'));
    await t.pumpAndSettle();
    e.calls.clear();
    await t.tap(find.text('Done'));
    await t.pumpAndSettle();
    expect(e.made('settle'), hasLength(1));
    await t.tap(find.text('Remove the outline'));
    await t.pumpAndSettle();
    expect(e.made('edit').single['label'], isNull);
  });

  testWidgets('closing while photos are read leaves nothing to say', (t) async {
    await begin(t, e);
    final s = sessionOf(t);
    e.emit({'event': 'progress', 'done': 20, 'total': 100});
    expect(s.working, 'Reading photos, 20 of 100');
    s.closeProject();
    // On its way while the project was closed.
    e.emit({'event': 'progress', 'done': 50, 'total': 100});
    expect(s.working, isNull);
    await t.pump();
  });

  testWidgets('the divider of a comparison goes as far as the mouse', (t) async {
    await begin(t, e);
    sessionOf(t).setCompare(const {'mode': 'before', 'at': 0.5, 'down': false});
    await t.pump();
    final wide = t.getSize(find.byType(Preview)).height * 9 / 16;
    final g = await t.startGesture(t.getCenter(find.byIcon(Icons.drag_indicator)), kind: PointerDeviceKind.mouse);
    // The first few pixels only say that this is a drag.
    await g.moveBy(const Offset(10, 0));
    final from = num_(sessionOf(t).compare['at']);
    // Four moves within one frame.
    for (var i = 0; i < 4; i++) {
      await g.moveBy(const Offset(20, 0));
    }
    expect(num_(sessionOf(t).compare['at']), closeTo(from + 80 / wide, 0.01));
    await g.up();
    await t.pump();
  });
}
