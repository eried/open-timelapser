/// The live picture and what lies on it.
library;

import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/gestures.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/panels.dart';
import 'package:opentimelapser/preview.dart';
import 'package:opentimelapser/session.dart' show ThumbStore;

import 'fake.dart';

void main() {
  late FakeEngine e;
  setUp(() => e = FakeEngine());

  Future<void> panel(WidgetTester t, PanelKind k) async {
    await t.tap(find.descendant(of: find.byType(Editor), matching: find.byIcon(k.icon)).last);
    await t.pump(const Duration(milliseconds: 300));
    // What belongs to it on the picture comes a frame later.
    await t.pump();
  }

  testWidgets('holding the picture shows the untouched photo until it is let go', (t) async {
    await begin(t, e);
    final at = t.getCenter(find.byType(Preview));
    List<Object?> compared() => [for (final c in e.made('compare')) (c['how'] as Json)['mode']];
    final g = await t.startGesture(at, kind: PointerDeviceKind.mouse);
    await t.pump(const Duration(milliseconds: 300));
    expect(compared(), isEmpty);
    await t.pump(const Duration(milliseconds: 300));
    expect(compared(), ['before']);
    expect(find.text('The untouched photo'), findsOneWidget);
    // The hand need not be still for that.
    await g.moveBy(const Offset(12, 0));
    await t.pump();
    expect(e.made('look'), isEmpty);
    await g.up();
    await t.pump();
    expect(compared(), ['before', 'off']);
    expect(find.text('The untouched photo'), findsNothing);
    expect(e.made('edit'), isEmpty);
    // Turning the view is no holding, however long it takes.
    final h = await t.startGesture(at, kind: PointerDeviceKind.mouse);
    await h.moveBy(const Offset(30, 0));
    await t.pump(const Duration(seconds: 1));
    await h.up();
    await t.pump();
    expect(compared(), ['before', 'off']);
    // While a move is recorded the picture stays what it is.
    e.now = const Status(duration: 3.3, photo: 12, fov: 80, flags: 3, drawn: 2);
    sessionOf(t).poke();
    await t.pump(const Duration(milliseconds: 20));
    final k = await t.startGesture(at, kind: PointerDeviceKind.mouse);
    await t.pump(const Duration(seconds: 1));
    await k.up();
    expect(compared(), ['before', 'off']);
    e.now = const Status(duration: 3.3, photo: 12, fov: 80, drawn: 3);
    await t.pump(const Duration(seconds: 1));
  });

  testWidgets('a tall video shows which part phones cover while the clock is placed', (t) async {
    (e.edit['fx'] as Map)['clock'] = true;
    await begin(t, e);
    expect(find.text('Covered on phones'), findsNothing);
    await panel(t, PanelKind.overlay);
    expect(find.text('Covered on phones'), findsOneWidget);
    final all = t.getRect(find.byType(Preview));
    expect(t.getCenter(find.text('Covered on phones')).dy, greaterThan(all.top + all.height * 0.78));
    sessionOf(t).edit({
      'view': {'aspect': 16 / 9},
    });
    await t.pump();
    expect(find.text('Covered on phones'), findsNothing);
  });

  testWidgets('the whole 360 has no clock, so there is no box to drag', (t) async {
    (e.edit['fx'] as Map)['clock'] = true;
    await begin(t, e);
    await panel(t, PanelKind.overlay);
    expect(find.byTooltip('Drag to move the clock'), findsOneWidget);
    sessionOf(t).edit({
      'view': {'projection': 'full'},
    });
    await t.pump();
    expect(find.byTooltip('Drag to move the clock'), findsNothing);
  });

  testWidgets('small pictures are kept as sharp as they are stored', (t) async {
    final dir = Directory.systemTemp.createTempSync('otl');
    addTearDown(() => dir.deleteSync(recursive: true));
    final file = File('${dir.path}/t00000.jpg');
    await t.runAsync(() async {
      final r = ui.PictureRecorder();
      Canvas(r).drawRect(const Rect.fromLTWH(0, 0, 256, 128), Paint()..color = const Color(0xFF336699));
      final png = await (await r.endRecording().toImage(256, 128)).toByteData(format: ui.ImageByteFormat.png);
      file.writeAsBytesSync(png!.buffer.asUint8List());
      final store = ThumbStore(() {});
      for (var i = 0; i < 200 && store[file.path] == null; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 10));
      }
      expect(store[file.path]?.height, 128);
      store.clear();
    });
  });
}
