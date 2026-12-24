import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:opentimelapser/controller.dart';
import 'package:opentimelapser/editor.dart';
import 'package:opentimelapser/engine.dart';
import 'package:opentimelapser/main.dart';
import 'package:opentimelapser/phone_sheet.dart';
import 'package:opentimelapser/style.dart';

import 'fake.dart';

const key = '0123456789abcdef0123456789abcdef';

/// The computer's end of the line.
class FakeSocket extends Stream<dynamic> implements WebSocket {
  final said = <Json>[];
  final _in = StreamController<dynamic>(sync: true);
  void tell(Json now) => _in.add(jsonEncode(now));

  /// The computer hangs up, with a reason as a number.
  void end(int code) {
    closeCode = code;
    _in.close();
  }

  @override
  int? closeCode;
  @override
  int get readyState => WebSocket.open;
  @override
  void add(dynamic data) => said.add(jsonDecode(data as String) as Json);
  @override
  Future<dynamic> close([int? code, String? reason]) async => unawaited(_in.close());
  @override
  StreamSubscription<dynamic> listen(void Function(dynamic)? onData, {Function? onError, void Function()? onDone, bool? cancelOnError}) =>
      _in.stream.listen(onData, onError: onError, onDone: onDone, cancelOnError: cancelOnError);
  @override
  dynamic noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

void main() {
  test('only links into a home network are taken', () {
    expect(Address.parse('http://192.168.1.20:5000/$key')?.socket.toString(), 'ws://192.168.1.20:5000/ws/$key');
    expect(Address.parse(' opentimelapser://10.0.0.4:81/$key ')?.port, 81);
    for (final bad in [
      'http://8.8.8.8:80/$key',
      'http://example.com:80/$key',
      'http://192.168.1.20/$key',
      'http://192.168.1.20:80/abc',
      'https://192.168.1.20:80/$key',
      'hello',
      '',
    ]) {
      expect(Address.parse(bad), isNull, reason: bad);
    }
  });

  Future<(FakeSocket, StreamController<List<double>>)> start(WidgetTester t, {Size size = const Size(412, 915)}) async {
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = size;
    addTearDown(t.view.reset);
    final (ws, hold) = (FakeSocket(), StreamController<List<double>>(sync: true));
    await t.pumpWidget(
      MaterialApp(
        theme: appTheme(),
        home: Controller(Address.parse('http://192.168.1.20:5000/$key')!, connect: (_) async => ws, held: hold.stream),
      ),
    );
    await t.pump();
    return (ws, hold);
  }

  /// The same, with a new line each time the phone calls.
  Future<List<FakeSocket>> calls(WidgetTester t) async {
    final lines = <FakeSocket>[];
    await t.pumpWidget(
      MaterialApp(
        theme: appTheme(),
        home: Controller(
          Address.parse('http://192.168.1.20:5000/$key')!,
          connect: (_) async {
            lines.add(FakeSocket());
            return lines.last;
          },
          held: const Stream.empty(),
        ),
      ),
    );
    await t.pump();
    return lines;
  }

  Json now({bool recording = false, bool aim = false, double rate = 1}) => //
  {
    'open': true,
    'playing': recording,
    'recording': recording,
    'aim': aim,
    'rate': rate,
    't': 0.0,
    'duration': 4.0,
  };

  testWidgets('holding records until let go, a tap goes on until the next', (t) async {
    final (ws, _) = await start(t);
    ws.tell(now());
    await t.pump();
    final at = t.getCenter(find.bySemanticsLabel('Record'));
    // A tap.
    final g = await t.startGesture(at);
    await g.up();
    expect(ws.said, [
      {'record': true},
    ]);
    ws.tell(now(recording: true));
    await t.pump();
    final h = await t.startGesture(at);
    await h.up();
    expect(ws.said.last, {'record': false});
    ws.tell(now());
    await t.pump();
    // Held down.
    ws.said.clear();
    final k = await t.startGesture(at);
    await t.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 600)));
    await k.up();
    expect(ws.said, [
      {'record': true},
      {'record': false},
    ]);
    await t.pumpWidget(const SizedBox());
  });

  testWidgets('movement is sent only while the view follows the phone', (t) async {
    final (ws, hold) = await start(t);
    ws.tell(now());
    hold.add([0, 0, 0, 1]);
    expect(ws.said, isEmpty);
    ws.tell(now(aim: true));
    hold.add([0, 0, 0, 1]);
    expect(ws.said.single['q'], [0, 0, 0, 1]);
    await t.pumpWidget(const SizedBox());
  });

  testWidgets('a finger turns the view, the slider sets the speed', (t) async {
    final (ws, _) = await start(t);
    ws.tell(now(rate: 0.5));
    await t.pump();
    expect(find.text('0.50x'), findsOneWidget);
    await t.dragFrom(const Offset(200, 300), const Offset(80, 0));
    expect(ws.said.where((s) => s['drag'] != null && (s['drag'] as List)[0] as num > 0), isNotEmpty);
    ws.said.clear();
    await t.tapAt(t.getRect(find.byType(RateSlider)).centerRight - const Offset(8, 0));
    expect(ws.said.last['rate'] as num, greaterThan(3));
    await t.pumpWidget(const SizedBox());
  });

  testWidgets('a finger takes the picture along, whatever shape it has', (t) async {
    // A wide picture on an upright phone, an upright one on a phone held sideways.
    for (final (size, shape) in const [(Size(412, 915), 16 / 9), (Size(915, 412), 9 / 16)]) {
      final (ws, _) = await start(t, size: size);
      ws.tell({...now(), 'aspect': shape});
      await t.pump();
      final room = t.getSize(find.descendant(of: find.byType(Controller), matching: find.byType(LayoutBuilder)).first);
      final wide = room.width < room.height * shape ? room.width : room.height * shape;
      final long = shape > 1 ? wide : wide / shape;
      final g = await t.startGesture(const Offset(120, 150));
      await g.moveBy(const Offset(40, 0));
      ws.said.clear();
      await g.moveBy(const Offset(100, 0));
      await g.up();
      final moved = [for (final s in ws.said) if (s['drag'] != null) (s['drag'] as List)[0] as num].fold<num>(0, (a, b) => a + b);
      expect(moved, closeTo(100 / long, 0.001), reason: '$size');
      await t.pumpWidget(const SizedBox());
    }
  });

  testWidgets('a phone that was thrown out waits to be asked back', (t) async {
    final lines = await calls(t);
    lines.last.tell(now());
    await t.pump();
    lines.last.end(4000);
    await t.pump();
    expect(find.text('Another phone took over.'), findsOneWidget);
    await t.pump(const Duration(seconds: 5));
    expect(lines, hasLength(1), reason: 'or two phones throw each other out for ever');
    await t.tap(find.text('Steer from here'));
    await t.pump();
    expect(lines, hasLength(2));
    lines.last.tell(now());
    await t.pump();
    expect(find.text('Another phone took over.'), findsNothing);
    await t.pumpWidget(const SizedBox());
  });

  testWidgets('a link that broke is made again', (t) async {
    final lines = await calls(t);
    lines.last.tell(now());
    await t.pump();
    lines.last.end(1006);
    await t.pump();
    expect(find.textContaining('The computer does not answer'), findsOneWidget);
    await t.pump(const Duration(seconds: 3));
    expect(lines, hasLength(2));
    await t.pumpWidget(const SizedBox());
  });

  testWidgets('a computer that went to sleep is noticed', (t) async {
    final lines = await calls(t);
    // One that has nothing new to tell still says so now and then.
    for (var i = 0; i < 5; i++) {
      lines.last.tell(now());
      await t.pump(const Duration(seconds: 2));
    }
    expect(lines, hasLength(1));
    expect(find.textContaining('does not answer'), findsNothing);
    await t.pump(const Duration(seconds: 5));
    expect(find.textContaining('The computer does not answer'), findsOneWidget);
    // Its buttons would do nothing.
    expect(t.widget<TextButton>(find.widgetWithText(TextButton, 'Play')).onPressed, isNull);
    await t.pump(const Duration(seconds: 3));
    expect(lines, hasLength(2));
    await t.pumpWidget(const SizedBox());
  });

  testWidgets('leaving ends the recording', (t) async {
    final (ws, _) = await start(t);
    ws.tell(now(recording: true));
    await t.pump();
    await t.pumpWidget(const SizedBox());
    expect(ws.said.last, {'record': false});
  });

  testWidgets('fits a phone held either way', (t) async {
    for (final size in const [Size(360, 640), Size(915, 412)]) {
      final (ws, _) = await start(t, size: size);
      ws.tell(now());
      await t.pump();
      expect(t.takeException(), isNull);
      await t.pumpWidget(const SizedBox());
    }
  });

  Future<FakeEngine> sheet(WidgetTester t, List<(String, String)> networks) async {
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = const Size(1480, 940);
    addTearDown(t.view.reset);
    final e = FakeEngine()..networks = networks;
    await t.pumpWidget(App(e));
    e.call('open', {'set': 'a'});
    await t.pump(const Duration(seconds: 1));
    await t.tap(find.byIcon(Icons.videocam_outlined).last);
    await t.pump(const Duration(milliseconds: 300));
    await t.tap(find.text('Steer with your phone'));
    await t.pumpAndSettle();
    return e;
  }

  testWidgets('on several networks the phone can be led to another one', (t) async {
    await sheet(t, const [('Wi-Fi', '192.168.1.20'), ('Ethernet', '10.0.0.7')]);
    expect(find.text('http://192.168.1.20:5000/$key'), findsOneWidget);
    await t.tap(find.byTooltip('The network your phone is on'));
    await t.pumpAndSettle();
    await t.tap(find.text('Ethernet, 10.0.0.7'));
    await t.pumpAndSettle();
    expect(find.text('http://10.0.0.7:5000/$key'), findsOneWidget);
    expect(find.text('http://192.168.1.20:5000/$key'), findsNothing);
    expect(t.takeException(), isNull);
    await t.tap(find.text('Close'));
    await t.pumpAndSettle();
  });

  testWidgets('without a network there is no code, only the reason', (t) async {
    final e = await sheet(t, const []);
    expect(find.textContaining('This computer is not on a network.'), findsOneWidget);
    expect(find.byType(QrPainter), findsNothing);
    e.networks = const [('Wi-Fi', '192.168.1.20')];
    await t.tap(find.text('Try again'));
    await t.pumpAndSettle();
    expect(find.text('http://192.168.1.20:5000/$key'), findsOneWidget);
    expect(find.byTooltip('The network your phone is on'), findsNothing, reason: 'nothing to choose');
    await t.tap(find.text('Close'));
    await t.pumpAndSettle();
  });

  testWidgets('the computer shows a code and opens the door only while needed', (t) async {
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = const Size(1480, 940);
    addTearDown(t.view.reset);
    final e = FakeEngine();
    await t.pumpWidget(App(e));
    e.call('open', {'set': 'a'});
    await t.pump(const Duration(seconds: 1));
    // Steering lives in the Camera panel, not the top bar.
    expect(find.byIcon(Icons.phone_android), findsNothing);
    await t.tap(find.byIcon(Icons.videocam_outlined).last);
    await t.pump(const Duration(milliseconds: 300));
    await t.tap(find.text('Steer with your phone'));
    await t.pumpAndSettle();
    expect(e.made('remote').single['on'], true);
    expect(find.text('http://192.168.1.20:5000/$key'), findsOneWidget);
    await t.tap(find.text('Close'));
    await t.pumpAndSettle();
    expect(e.made('remote').last['on'], false);
    // With a phone it stays open.
    await t.tap(find.text('Steer with your phone'));
    await t.pumpAndSettle();
    e.emit({'event': 'remote', 'linked': true});
    await t.pump();
    expect(find.text('Phone connected'), findsWidgets);
    await t.tap(find.text('Done'));
    await t.pumpAndSettle();
    // Connected: the top bar and the panel both say so.
    expect(find.byTooltip('Phone connected'), findsOneWidget);
    expect(find.widgetWithText(OutlinedButton, 'Phone connected'), findsOneWidget);
    expect(e.made('remote').last['on'], true);
  });
}
