/// The phone as a camera handle for the app on a computer.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'editor.dart';
import 'engine.dart';
import 'session.dart';
import 'style.dart';

/// Where the app on the computer waits. Comes from its QR code.
class Address {
  const Address(this.host, this.port, this.key);
  final String host, key;
  final int port;

  /// Takes the link from the code, however it got here. Only addresses inside a home
  /// network count, so a link from a web page can't connect the phone to a stranger.
  static Address? parse(String text) {
    final u = Uri.tryParse(text.trim());
    if (u == null || !const ['http', 'opentimelapser'].contains(u.scheme) || !u.hasPort) return null;
    final key = u.path.replaceFirst('/', '');
    if (!RegExp(r'^[0-9a-f]{32}$').hasMatch(key)) return null;
    final ip = InternetAddress.tryParse(u.host);
    if (ip == null || ip.type != InternetAddressType.IPv4) return null;
    final [a, b, _, _] = ip.rawAddress;
    final near = a == 10 || a == 127 || (a == 172 && b >= 16 && b < 32) || (a == 192 && b == 168) || (a == 169 && b == 254) || (a == 100 && b >= 64 && b < 128);
    return near ? Address(u.host, u.port, key) : null;
  }

  Uri get socket => Uri(scheme: 'ws', host: host, port: port, path: '/ws/$key');
}

/// How the phone is held and links that open the app. Comes from Android.
abstract final class Phone {
  static const _links = MethodChannel('opentimelapser/link');
  static const _hold = EventChannel('opentimelapser/hold');

  static Future<String?> firstLink() async {
    try {
      return await _links.invokeMethod<String>('first');
    } on MissingPluginException {
      return null;
    }
  }

  static void onLink(void Function(String) f) => _links.setMethodCallHandler((c) async => f(c.arguments as String));

  /// Quaternions x, y, z, w from phone to earth.
  static Stream<List<double>> get held => _hold.receiveBroadcastStream().map((v) => [for (final x in v as List) (x as num).toDouble()]);
}

/// Asks for the code, or opens the controller when it came with a link.
class ControllerHome extends StatefulWidget {
  const ControllerHome({super.key});
  @override
  State<ControllerHome> createState() => _ControllerHomeState();
}

class _ControllerHomeState extends State<ControllerHome> {
  final _text = TextEditingController();
  String? _wrong;

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  void _go() {
    final a = Address.parse(_text.text);
    if (a == null) {
      setState(() => _wrong = 'This is not the address from the computer. It starts with http and ends with a long code.');
      return;
    }
    Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => Controller(a)));
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(backgroundColor: Tone.dusk, title: const Text('Steer a computer')),
    body: SafeArea(
      child: ListView(
        padding: const EdgeInsets.all(24),
        children: [
          const Text('1. Open a timelapse on the computer.', style: TextStyle(fontSize: 16)),
          const SizedBox(height: 10),
          const Text('2. In Framing, press Steer with your phone.', style: TextStyle(fontSize: 16)),
          const SizedBox(height: 10),
          const Text('3. Scan the code with the camera of this phone and open the link.', style: TextStyle(fontSize: 16)),
          const SizedBox(height: 28),
          const Quiet('Or type the address shown under the code.'),
          const SizedBox(height: 8),
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Expanded(
                child: TextField(
                  controller: _text,
                  keyboardType: TextInputType.url,
                  autocorrect: false,
                  decoration: InputDecoration(labelText: 'Address', border: const OutlineInputBorder(), errorText: _wrong, errorMaxLines: 3),
                  onSubmitted: (_) => _go(),
                ),
              ),
              const SizedBox(width: 10),
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: FilledButton(onPressed: _go, child: const Text('Connect')),
              ),
            ],
          ),
        ],
      ),
    ),
  );
}

class Controller extends StatefulWidget {
  const Controller(this.address, {super.key, this.connect, this.held});
  final Address address;

  /// Replaced in tests.
  final Future<WebSocket> Function(Uri)? connect;
  final Stream<List<double>>? held;
  @override
  State<Controller> createState() => _ControllerState();
}

class _ControllerState extends State<Controller> with WidgetsBindingObserver {
  WebSocket? _ws;
  StreamSubscription<List<double>>? _hold;
  Json _now = const {};
  Uint8List? _pic;
  String? _trouble;
  bool _gone = false;

  /// Another phone steers now. This one comes back only when asked to, or both would go on
  /// throwing each other out.
  bool _taken = false;
  Timer? _again, _silence;
  double _scale = 1;
  DateTime? _pressed;

  bool get _recording => _now['recording'] == true;
  bool get _aim => _now['aim'] == true;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _link();
    _hold = (widget.held ?? Phone.held).listen((q) {
      if (_aim) _say({'q': q});
    }, onError: (_) {});
  }

  @override
  void dispose() {
    // The move ends here, not at the end of the video.
    if (_recording) _say(const {'record': false});
    _gone = true;
    WidgetsBinding.instance.removeObserver(this);
    _again?.cancel();
    _silence?.cancel();
    _hold?.cancel();
    _ws?.close();
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    // A phone in a pocket should not go on recording.
    if (state == AppLifecycleState.paused && _recording) _say({'record': false});
  }

  Future<void> _link() async {
    WebSocket? ws;
    try {
      ws = await (widget.connect ?? (u) => WebSocket.connect('$u').timeout(const Duration(seconds: 6)))(widget.address.socket);
      if (_gone) {
        await ws.close();
        return;
      }
      _ws = ws;
      setState(() => _trouble = null);
      _heard();
      await for (final m in ws) {
        if (_gone || _ws != ws) return;
        _heard();
        if (m is String) {
          setState(() => _now = jsonDecode(m) as Json);
        } else if (m is List<int>) {
          setState(() => _pic = Uint8List.fromList(m));
          _say(const {'got': true});
        }
      }
    } on Exception catch (e) {
      if (_gone) return;
      if ('$e'.contains('not upgraded')) {
        setState(() => _trouble = 'This code is not valid any more. Scan the new one on the computer.');
        return;
      }
    }
    if (_ws == ws) _lost(ws?.closeCode);
  }

  /// A computer that sleeps says no goodbye. One that is there tells how it goes every two seconds.
  void _heard() {
    _silence?.cancel();
    _silence = Timer(const Duration(seconds: 6), _lost);
  }

  void _lost([int? code]) {
    if (_gone) return;
    _silence?.cancel();
    final old = _ws;
    _ws = null;
    old?.close();
    setState(() {
      _taken = code == 4000;
      _trouble = _taken ? 'Another phone took over.' : 'The computer does not answer. Check that both are on the same network. Trying again.';
    });
    if (!_taken) _again = Timer(const Duration(seconds: 2), _link);
  }

  void _back() {
    setState(() {
      _taken = false;
      _trouble = null;
      _now = const {};
    });
    _link();
  }

  /// The longer side of the picture as it is fitted into this room. A finger moves in parts of
  /// it, so the spot under it stays there.
  double _long(Size room) {
    final shape = num_(_now['aspect']);
    if (shape <= 0) return room.longestSide;
    final wide = math.min(room.width, room.height * shape);
    return math.max(wide, wide / shape);
  }

  void _say(Json o) {
    final ws = _ws;
    if (ws != null && ws.readyState == WebSocket.open) ws.add(jsonEncode(o));
  }

  void _down() {
    if (_recording) {
      _pressed = null;
      _say(const {'record': false});
    } else {
      _pressed = DateTime.now();
      _say(const {'record': true});
      HapticFeedback.mediumImpact();
    }
  }

  /// Held down it records until let go. A short tap keeps recording until the next one.
  void _up() {
    final p = _pressed;
    _pressed = null;
    if (p != null && DateTime.now().difference(p) > const Duration(milliseconds: 450)) _say(const {'record': false});
  }

  @override
  Widget build(BuildContext context) {
    final open = _trouble == null && _now['open'] == true;
    final wide = MediaQuery.orientationOf(context) == Orientation.landscape;
    final picture = LayoutBuilder(
      builder: (context, c) => GestureDetector(
        behavior: HitTestBehavior.opaque,
        onScaleStart: (_) => _scale = 1,
        onScaleUpdate: (d) {
          final long = _long(c.biggest);
          _say({
            'drag': [d.focalPointDelta.dx / long, d.focalPointDelta.dy / long],
            if (d.scale != _scale) 'zoom': d.scale / _scale,
          });
          _scale = d.scale;
        },
        child: Center(
          child: !open || _pic == null
              ? Padding(
                  padding: const EdgeInsets.all(28),
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Text(
                        _trouble ?? (_now.isEmpty ? 'Connecting' : 'Open a timelapse on the computer.'),
                        textAlign: TextAlign.center,
                        style: TextStyle(color: Tone.fog, fontSize: 15),
                      ),
                      if (_taken) ...[const SizedBox(height: 16), FilledButton(onPressed: _back, child: const Text('Steer from here'))],
                    ],
                  ),
                )
              : Image.memory(_pic!, gaplessPlayback: true, fit: BoxFit.contain, width: c.maxWidth, height: c.maxHeight, semanticLabel: 'Live picture'),
        ),
      ),
    );
    final rate = num_(_now['rate'], 1);
    final speed = Row(
      children: [
        Text('Speed', style: quiet),
        const SizedBox(width: 8),
        Expanded(child: SizedBox(height: 48, child: RateSlider(rate, (v) => _say({'rate': v})))),
        SizedBox(
          width: 46,
          child: Text(times(rate), style: digits, textAlign: TextAlign.end),
        ),
      ],
    );
    final playing = _now['playing'] == true;
    final buttons = Row(
      mainAxisAlignment: MainAxisAlignment.spaceBetween,
      children: [
        _Side(playing ? Icons.pause : Icons.play_arrow, playing ? 'Pause' : 'Play', open ? () => _say({'play': !playing}) : null),
        Semantics(
          button: true,
          label: _recording ? 'Stop' : 'Record',
          onTap: () => _say({'record': !_recording}),
          excludeSemantics: true,
          child: Listener(
            onPointerDown: open ? (_) => _down() : null,
            onPointerUp: (_) => _up(),
            onPointerCancel: (_) => _up(),
            child: AnimatedContainer(
              duration: const Duration(milliseconds: 140),
              width: 78,
              height: 78,
              decoration: BoxDecoration(
                color: open ? Tone.brake : Tone.ridge,
                border: Border.all(color: Tone.snow, width: 4),
                borderRadius: BorderRadius.circular(_recording ? 20 : 39),
              ),
            ),
          ),
        ),
        _Side(Icons.filter_center_focus, _aim ? 'Recentre' : 'Follow phone', open ? () => _say(const {'recentre': true}) : null),
      ],
    );
    final controls = Padding(
      padding: const EdgeInsets.fromLTRB(20, 4, 20, 16),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          if (open)
            Text(
              _aim || _recording ? 'Turn the phone to look around. Drag to fine tune.' : 'Drag to look around, or press Follow phone and turn it.',
              textAlign: TextAlign.center,
              style: quiet,
            ),
          speed,
          const SizedBox(height: 6),
          buttons,
        ],
      ),
    );
    return Scaffold(
      body: SafeArea(
        child: Stack(
          children: [
            wide
                ? Row(
                    children: [
                      Expanded(child: picture),
                      SizedBox(width: 320, child: Center(child: controls)),
                    ],
                  )
                : Column(
                    children: [
                      Expanded(child: picture),
                      controls,
                    ],
                  ),
            Positioned(
              left: 4,
              top: 4,
              child: IconButton(tooltip: 'Leave', onPressed: () => Navigator.maybePop(context), icon: const Icon(Icons.close)),
            ),
          ],
        ),
      ),
    );
  }
}

class _Side extends StatelessWidget {
  const _Side(this.icon, this.label, this.onTap);
  final IconData icon;
  final String label;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) => SizedBox(
    width: 100,
    child: TextButton(
      style: TextButton.styleFrom(foregroundColor: Tone.snow, padding: const EdgeInsets.symmetric(vertical: 10)),
      onPressed: onTap,
      child: Column(
        children: [
          Icon(icon, size: 26),
          const SizedBox(height: 4),
          Text(label, style: const TextStyle(fontSize: 12)),
        ],
      ),
    ),
  );
}
