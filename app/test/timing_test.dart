/// What the screens say about photos, light and time.
library;

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/main.dart';
import 'package:opentimelapser/panels.dart';
import 'package:opentimelapser/style.dart';

import 'fake.dart';

/// Also says how many pictures of each smoothed range the video shows.
class _Fast extends FakeEngine {
  int shown = 0;
  @override
  dynamic call(String op, [Json args = const {}]) {
    final r = super.call(op, args);
    return op == 'project' ? {...r as Json, 'smooth_shown': [for (final _ in (edit['smooth'] as List?) ?? const []) shown]} : r;
  }
}

void main() {
  Future<void> start(WidgetTester t, FakeEngine e) async {
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = const Size(1480, 940);
    addTearDown(t.view.reset);
    await t.pumpWidget(App(e));
    e.call('open', {'set': 'a'});
    await t.pump();
    await t.pump(const Duration(seconds: 1));
    e.calls.clear();
  }

  testWidgets('smoothing that is never seen says so', (t) async {
    final e = _Fast()..ai = true;
    e.edit['smooth'] = [
      {'from': 2, 'to': 5, 'per': 3},
    ];
    await start(t, e);
    await t.sendKeyEvent(LogicalKeyboardKey.keyM);
    await t.pump(const Duration(milliseconds: 300));
    const says = 'The video is too fast here to show AI pictures.';
    await t.tap(find.bySemanticsLabel(RegExp(r'^Photo 9,')));
    await t.pump();
    expect(find.text(says), findsNothing);
    await t.tap(find.bySemanticsLabel(RegExp(r'^Photo 3,')));
    await t.pump();
    expect(find.text(says), findsOneWidget);
    // Slowed down, some are.
    e.shown = 6;
    e.emit({'event': 'edited'});
    await t.pump();
    expect(find.text(says), findsNothing);
  });

  testWidgets('where the sky of flat photos ends is set beside the light that needs it', (t) async {
    final e = FakeEngine()..photos = {'is_360': false, 'width': 6000, 'height': 4000, 'fov': 74.0};
    await start(t, e);
    Future<void> light() async {
      await t.tap(find.descendant(of: find.byType(Editor), matching: find.byIcon(PanelKind.light.icon)).last);
      await t.pump(const Duration(milliseconds: 300));
    }

    await light();
    final dial = find.byWidgetPredicate((w) => w is Dial && w.label == 'The sky ends');
    expect(dial, findsOneWidget);
    t.widget<Dial>(dial).onChanged!(0.7);
    await t.pump();
    expect((e.edit['view'] as Map)['horizon'], 0.7);
    (e.edit['light'] as Map)['preset'] = 'sunset';
    e.emit({'event': 'edited', 'frames': true});
    await t.pump();
    expect(dial, findsNothing, reason: 'the whole picture is measured');
  });
}
