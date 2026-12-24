/// What an export does before its first picture and after its last.
library;

import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:opentimelapser/main.dart';

import 'fake.dart';

void main() {
  testWidgets('an export says when it lines up photos first, and when it finishes', (t) async {
    final e = FakeEngine();
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = const Size(1480, 940);
    addTearDown(t.view.reset);
    await t.pumpWidget(App(e));
    e.call('open', {'set': 'a'});
    await t.pump();
    await t.pump(const Duration(seconds: 1));
    await t.tap(find.text('Export'));
    await t.pumpAndSettle();
    e.emit({'event': 'export', 'state': 'preparing', 'done': 0, 'total': 1, 'note': 'Lining up the photos'});
    await t.pump();
    expect(find.text('Lining up the photos'), findsOneWidget);
    expect(find.textContaining('Making AI'), findsNothing);
    e.emit({'event': 'export', 'state': 'running', 'item': 1, 'items': 1, 'done': 100, 'total': 100, 'left': 0.0, 'note': 'Finishing'});
    await t.pump();
    expect(find.text('Finishing'), findsOneWidget);
    expect(find.textContaining('100% done'), findsNothing);
    // Said only while it is so.
    e.emit({'event': 'export', 'state': 'running', 'item': 1, 'items': 1, 'done': 30, 'total': 100, 'left': 5.0, 'note': null});
    await t.pump();
    expect(find.textContaining('30% done'), findsOneWidget);
  });
}
