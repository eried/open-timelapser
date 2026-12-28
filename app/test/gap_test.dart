/// The window that shows one gap filled each way.
library;

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:opentimelapser/gap_explorer.dart';
import 'package:opentimelapser/manager.dart';

import 'fake.dart';

void main() {
  late FakeEngine e;
  setUp(() => e = FakeEngine());

  Future<void> open(WidgetTester t, {Size size = const Size(1480, 940)}) async {
    await begin(t, e, size: size);
    sessionOf(t).showManager(true, show: 'gaps');
    await t.pump(const Duration(milliseconds: 300));
    await t.tap(find.descendant(of: find.byType(PhotoManager), matching: find.text('Compare')));
    await t.pump();
    await t.pump(const Duration(milliseconds: 300));
  }

  Finder inside(Finder f) => find.descendant(of: find.byType(GapExplorer), matching: f);

  testWidgets('it looks at one place at a time, and shows the last one asked for', (t) async {
    e.slow = const Duration(seconds: 2);
    await open(t);
    expect(e.made('gap_look'), hasLength(1));
    // Moved twice before the first pictures are there.
    await t.drag(inside(find.byType(Slider)), const Offset(100, 0));
    await t.pump();
    await t.drag(inside(find.byType(Slider)), const Offset(200, 0));
    await t.pump();
    expect(e.made('gap_look'), hasLength(1));
    await t.pump(const Duration(seconds: 2));
    // Those are of a place the slider left long ago.
    expect(inside(find.byType(Image)), findsNothing);
    expect(e.made('gap_look'), hasLength(2));
    await t.pump(const Duration(seconds: 2));
    await t.pump();
    final k = t.widget<Slider>(inside(find.byType(Slider))).value;
    expect(e.made('gap_look').last['k'], k);
    expect([for (final i in t.widgetList<Image>(inside(find.byType(Image)))) '${i.image}'.contains('b-$k.jpg')], contains(true));
    expect(inside(find.byType(CircularProgressIndicator)), findsNothing);
    await t.pump(const Duration(seconds: 3));
    expect(e.made('gap_look'), hasLength(2));
  });

  testWidgets('it marks the way in use, also when that is left to the app', (t) async {
    for (final (ai, project, gap, marked) in const [
      (true, null, null, 'AI'),
      (false, null, null, 'Blend'),
      (true, 'motion', null, 'Motion'),
      (true, 'motion', 'blend', 'Blend'),
    ]) {
      e = FakeEngine()..ai = ai;
      e.edit['gap'] = project;
      if (gap != null) e.edit['gaps'] = <String, dynamic>{'50': gap};
      await open(t);
      await t.pumpAndSettle();
      expect(inside(find.textContaining('(in use)')), findsOneWidget, reason: marked);
      expect(inside(find.text('$marked  (in use)')), findsOneWidget);
      await t.pumpWidget(const SizedBox());
    }
  });

  testWidgets('it fits the window of a small laptop', (t) async {
    e.ai = true;
    await open(t, size: const Size(1280, 640));
    await t.pumpAndSettle();
    expect(t.takeException(), isNull);
    await t.ensureVisible(inside(find.text('Close')));
    await t.pumpAndSettle();
    await t.tap(inside(find.text('Close')));
    await t.pumpAndSettle();
    expect(find.byType(GapExplorer), findsNothing);
  });
}
