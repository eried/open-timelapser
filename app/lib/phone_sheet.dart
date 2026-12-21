/// The code a phone scans to steer the camera.
library;

import 'package:material_ui/material_ui.dart';

import 'session.dart';
import 'style.dart';

class PhoneSheet extends StatefulWidget {
  const PhoneSheet(this.session, {super.key});
  final Session session;
  @override
  State<PhoneSheet> createState() => _PhoneSheetState();
}

class _PhoneSheetState extends State<PhoneSheet> {
  String? _url;
  List<List<bool>> _qr = const [];
  Session get s => widget.session;

  @override
  void initState() {
    super.initState();
    final r = s.run('remote', {'on': true});
    if (r == null) return;
    _url = r['url'] as String;
    _qr = [for (final row in r['qr'] as List) List<bool>.from(row as List)];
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
                : _url == null
                ? const [Text('The connection for the phone could not be opened.')]
                : [
                    const Text('Scan this with the camera of your phone. Both need to be on the same network.'),
                    const SizedBox(height: 16),
                    Center(
                      child: Semantics(
                        label: 'QR code with the address for your phone',
                        image: true,
                        child: SizedBox.square(dimension: 260, child: CustomPaint(painter: QrPainter(_qr))),
                      ),
                    ),
                    const SizedBox(height: 14),
                    SelectableText(_url!, style: quiet.merge(digits)),
                    const SizedBox(height: 8),
                    const Quiet('If the phone finds nothing, let Open Timelapser through the firewall of this computer on private networks. Guest networks often keep devices apart.'),
                  ],
          ),
        ),
      ),
      actions: [
        if (linked) TextButton(onPressed: _end, child: const Text('Disconnect')),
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
