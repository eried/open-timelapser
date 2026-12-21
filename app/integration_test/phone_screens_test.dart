/// Draws the phone's two screens side by side at phone size, with real fonts, so they
/// can be photographed on a computer when no phone is free. The steering screen gets
/// a picture from OTL_PHONE_PIC, as the computer would send it.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:opentimelapser/controller.dart';
import 'package:opentimelapser/style.dart';

/// The computer's end of the line.
class _Socket extends Stream<dynamic> implements WebSocket {
  final _in = StreamController<dynamic>();
  void tell(Object m) => _in.add(m);
  @override
  int get readyState => WebSocket.open;
  @override
  void add(dynamic data) {}
  @override
  Future<dynamic> close([int? code, String? reason]) async => unawaited(_in.close());
  @override
  StreamSubscription<dynamic> listen(void Function(dynamic)? onData, {Function? onError, void Function()? onDone, bool? cancelOnError}) =>
      _in.stream.listen(onData, onError: onError, onDone: onDone, cancelOnError: cancelOnError);
  @override
  dynamic noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

void main() {
  final b = IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  b.framePolicy = LiveTestWidgetsFlutterBindingFramePolicy.fullyLive;
  final shot = Platform.environment['OTL_TOUR_SHOT'];
  final out = Platform.environment['OTL_TOUR_OUT'];
  final pic = Platform.environment['OTL_PHONE_PIC'];

  testWidgets('phone screens', (t) async {
    Future<void> wait(int ms) async {
      final end = DateTime.now().add(Duration(milliseconds: ms));
      while (DateTime.now().isBefore(end)) {
        await t.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 50)));
        await t.pump();
      }
    }

    final ws = _Socket();
    final address = Address.parse('http://192.168.1.20:5000/0123456789abcdef0123456789abcdef')!;
    Widget phone(Widget child) => Container(
      margin: const EdgeInsets.all(14),
      decoration: BoxDecoration(border: Border.all(color: Tone.ridge, width: 2), borderRadius: BorderRadius.circular(18)),
      clipBehavior: Clip.antiAlias,
      child: SizedBox(
        width: 412,
        height: 915,
        child: MediaQuery(
          data: const MediaQueryData(size: Size(412, 915)),
          child: MaterialApp(debugShowCheckedModeBanner: false, theme: appTheme(), home: child),
        ),
      ),
    );
    await t.pumpWidget(
      ColoredBox(
        color: const Color(0xFF0B0E13),
        child: Center(
          child: FittedBox(
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                phone(const ControllerHome()),
                phone(Controller(address, connect: (_) async => ws, held: const Stream.empty())),
              ],
            ),
          ),
        ),
      ),
    );
    await wait(500);
    ws.tell(jsonEncode({'open': true, 'playing': false, 'recording': false, 'aim': true, 'rate': 1.0, 't': 0.0, 'duration': 10.0}));
    if (pic != null) ws.tell((await t.runAsync(() => File(pic).readAsBytes()))!.toList());
    await wait(2500);
    await t.runAsync(() => Process.run(shot!, ['$out/p-phone.png']));
  }, skip: shot == null || out == null);
}
