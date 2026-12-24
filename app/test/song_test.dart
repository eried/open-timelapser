/// The song beside the video.
library;

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/main.dart';
import 'package:opentimelapser/panels.dart';
import 'package:opentimelapser/style.dart';

import 'fake.dart';

void main() {
  testWidgets('the song can be made quieter, as one step', (t) async {
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = const Size(1480, 940);
    addTearDown(t.view.reset);
    final e = FakeEngine();
    e.edit['music'] = {...e.edit['music'] as Json, 'path': '/music/song.mp3'};
    await t.pumpWidget(App(e));
    e.call('open', {'set': 'a'});
    await t.pump(const Duration(seconds: 1));
    await t.tap(find.byIcon(PanelKind.speed.icon).last);
    await t.pump(const Duration(milliseconds: 300));
    final dial = find.byWidgetPredicate((w) => w is SpokenSlider && w.label == 'How loud');
    await Scrollable.ensureVisible(t.element(dial), alignment: 0.5);
    await t.pump();
    expect(t.widget<SpokenSlider>(dial).value, 1.0);
    e.calls.clear();
    await t.drag(dial, Offset(-t.getSize(dial).width / 8, 0));
    await t.pump();
    expect((e.edit['music'] as Json)['volume'] as double, inInclusiveRange(0.2, 0.8));
    expect(e.made('edit').map((c) => c['label']).toSet(), {'music'});
    expect(e.made('settle'), isNotEmpty);
    expect(t.takeException(), isNull);
  });
}
