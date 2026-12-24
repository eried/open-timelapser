/// Timelapses of flat photos.
library;

import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/main.dart';
import 'package:opentimelapser/panels.dart';
import 'package:opentimelapser/style.dart';

import 'fake.dart';

void main() {
  testWidgets('one from a crooked tripod can be straightened', (t) async {
    final e = FakeEngine()..photos = {'is_360': false, 'width': 6000, 'height': 4000, 'fov': 74.0};
    e.edit['view'] = {...e.edit['view'] as Json, 'aspect': 1.5, 'fov': 74.0, 'pitch': 0.0};
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = const Size(1480, 940);
    addTearDown(t.view.reset);
    await t.pumpWidget(App(e));
    e.call('open', {'set': 'a'});
    await t.pump();
    await t.pump(const Duration(seconds: 1));
    await t.tap(find.descendant(of: find.byType(Editor), matching: find.byIcon(PanelKind.steady.icon)).last);
    await t.pump(const Duration(milliseconds: 300));

    final dial = find.byWidgetPredicate((w) => w is SpokenSlider && w.label == 'Lean left or right');
    await t.scrollUntilVisible(dial, 200, scrollable: find.byType(Scrollable).last);
    // Only what a flat photo can do.
    expect(find.text('Level the horizon'), findsNothing);
    expect(find.text('Lean forward or back'), findsNothing);
    e.calls.clear();
    await t.tapAt(t.getCenter(dial) + const Offset(20, 0));
    await t.pump();
    final view = (e.made('edit').single['patch'] as Json)['view'] as Json;
    expect(view.keys, ['level_roll']);
    expect(view['level_roll'], inInclusiveRange(0.5, 10));
    expect(e.made('settle'), hasLength(1));
  });
}
