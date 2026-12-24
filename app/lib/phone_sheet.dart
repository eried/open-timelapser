/// The code a phone scans to steer the camera.
library;

import 'package:material_ui/material_ui.dart';

import 'engine.dart';
import 'session.dart';
import 'style.dart';

class PhoneSheet extends StatefulWidget {
  const PhoneSheet(this.session, {super.key});
  final Session session;
  @override
  State<PhoneSheet> createState() => _PhoneSheetState();
}

class _PhoneSheetState extends State<PhoneSheet> {
  /// The networks a phone can come over, the likeliest first, and the one chosen.
  List<Json> _ways = const [];
  int _way = 0;
  String? _why;
  Session get s => widget.session;

  @override
  void initState() {
    super.initState();
    _ask();
  }

  void _ask() {
    try {
      final r = s.engine.call('remote', {'on': true}) as Json;
      _ways = List<Json>.from(r['ways'] as List);
      _way = 0;
      _why = null;
    } on EngineError catch (e) {
      _why = e.message;
    }
  }

  @override
  void dispose() {
    // Without a phone the door closes again.
    if (!s.phone.value) s.run('remote', {'on': false});
    super.dispose();
  }

  void _end() {
    s.run('remote', {'on': false});
    s.phone.value = false;
    Navigator.pop(context);
  }

  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
    valueListenable: s.phone,
    builder: (context, linked, _) => AlertDialog(
      title: Text(linked ? 'Phone connected' : 'Steer with your phone'),
      content: SizedBox(
        width: 380,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: linked
                ? const [Text('Press Record on the phone and move it like a camera. The move appears here as a take.')]
                : _why != null
                ? [Text(_why!)]
                : [
                    const Text('Scan this with the camera of your phone. Both need to be on the same network.'),
                    const SizedBox(height: 16),
                    Center(
                      child: Semantics(
                        label: 'QR code with the address for your phone',
                        image: true,
                        child: SizedBox.square(
                          dimension: 260,
                          child: CustomPaint(
                            painter: QrPainter([for (final row in _ways[_way]['qr'] as List) List<bool>.from(row as List)]),
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(height: 14),
                    SelectableText(_ways[_way]['url'] as String, style: quiet.merge(digits)),
                    const SizedBox(height: 8),
                    // A computer can be on several networks, and only one of them has the phone on it.
                    if (_ways.length > 1)
                      Padding(
                        padding: const EdgeInsets.only(bottom: 4),
                        child: Combo<int>(
                          tip: 'The network your phone is on',
                          label: Text(_ways[_way]['name'] as String, style: digitsAt13),
                          lines: [
                            for (final (i, w) in _ways.indexed) (value: i, child: Text('${w['name']}, ${Uri.parse(w['url'] as String).host}'), on: i == _way),
                          ],
                          onPicked: (i) => setState(() => _way = i),
                        ),
                      ),
                    const Quiet('If the phone finds nothing, let Open Timelapser through the firewall of this computer on private networks. Guest networks often keep devices apart.'),
                  ],
          ),
        ),
      ),
      actions: [
        if (linked) TextButton(onPressed: _end, child: const Text('Disconnect')) else if (_why != null) TextButton(onPressed: () => setState(_ask), child: const Text('Try again')),
        FilledButton(onPressed: () => Navigator.pop(context), child: Text(linked ? 'Done' : 'Close')),
      ],
    ),
  );
}

class QrPainter extends CustomPainter {
  QrPainter(this.rows);
  final List<List<bool>> rows;

  @override
  void paint(Canvas canvas, Size size) {
    canvas.drawRRect(RRect.fromRectAndRadius(Offset.zero & size, const Radius.circular(6)), Paint()..color = const Color(0xFFFFFFFF));
    if (rows.isEmpty) return;
    // Cameras need a light edge of four squares.
    final k = size.width / (rows.length + 8);
    final dark = Paint()
      ..color = const Color(0xFF000000)
      ..isAntiAlias = false;
    for (var y = 0; y < rows.length; y++) {
      for (var x = 0; x < rows.length; x++) {
        if (rows[y][x]) canvas.drawRect(Rect.fromLTWH((x + 4) * k, (y + 4) * k, k, k), dark);
      }
    }
  }

  @override
  bool shouldRepaint(QrPainter old) => old.rows != rows;
}
