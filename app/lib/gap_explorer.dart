/// One gap seen each way it can be filled, side by side, to choose how it is filled.
library;

import 'dart:io';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import 'engine.dart';
import 'panels.dart' show gapNames;
import 'session.dart';
import 'style.dart';

class GapExplorer extends StatefulWidget {
  const GapExplorer(this.s, this.gap, {super.key});
  final Session s;

  /// As the engine lists it: `at` (first missing photo), `len`, `how`.
  final Json gap;

  static Future<void> show(BuildContext context, Session s, Json gap) => showDialog(context: context, builder: (_) => GapExplorer(s, gap));

  @override
  State<GapExplorer> createState() => _GapExplorerState();
}

class _GapExplorerState extends State<GapExplorer> {
  double _k = 0.5;
  Map<String, String> _files = {};

  /// One place is looked at at a time. Asked for another meanwhile, that one is next.
  bool _looking = false, _again = false;
  String? _problem;
  String? _detail;

  @override
  void initState() {
    super.initState();
    _look();
  }

  Future<void> _look() async {
    _again = _looking;
    if (_looking) return;
    setState(() => _looking = true);
    do {
      _again = false;
      try {
        final a = _aspect;
        final (w, h) = a >= 1 ? (480, (480 / a).round()) : ((480 * a).round(), 480);
        final r = await widget.s.engine.callSlow('gap_look', {'at': widget.gap['at'], 'k': _k, 'w': w, 'h': h}) as Json;
        // The next look has taken these files away.
        if (_again) continue;
        _files = Map<String, String>.from(r['files'] as Map);
        final why = r['ai_problem'];
        _problem = why == null ? null : 'The AI picture could not be made, so only ${gapNames['blend']} and ${gapNames['motion']} are shown. $why';
        _detail = r['ai_detail'] as String?;
      } on EngineError catch (e) {
        _problem = e.message;
      }
    } while (_again && mounted);
    if (mounted) setState(() => _looking = false);
  }

  /// Width over height of the video being made.
  double get _aspect {
    final v = widget.s.model?.edit['view'] as Map?;
    return v?['projection'] == 'full' ? 2 : ((v?['aspect'] as num?)?.toDouble() ?? 16 / 9);
  }

  void _use(String how) {
    widget.s.edit({
      'gaps': {'${widget.gap['at']}': how},
    });
    Navigator.of(context).pop();
  }

  @override
  Widget build(BuildContext context) {
    final (a, n) = ((widget.gap['at'] as int) + 1, widget.gap['len'] as int);
    final ways = [
      for (final k in gapNames.keys)
        if (_files.containsKey(k) || (_files.isEmpty && k != 'ai')) k,
    ];
    return Dialog(
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 1080),
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(20),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(n == 1 ? 'Photo $a missing' : 'Photos $a to ${a + n - 1} missing', style: const TextStyle(fontSize: 20, fontWeight: FontWeight.w600)),
              const SizedBox(height: 6),
              const Quiet('The same moment filled each way. Move the slider to look across the gap.'),
              const SizedBox(height: 14),
              Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  for (final k in ways) ...[if (k != ways.first) const SizedBox(width: 12), Expanded(child: _pick(k))],
                ],
              ),
              if (_problem != null)
                Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: Tooltip(
                    message: _detail ?? '',
                    child: Text(_problem!, style: TextStyle(color: Tone.brake, fontSize: 13)),
                  ),
                ),
              const SizedBox(height: 10),
              Row(
                children: [
                  const Quiet('Before'),
                  Expanded(
                    child: Slider(value: _k, onChanged: (v) => setState(() => _k = v), onChangeEnd: (_) => _look()),
                  ),
                  const Quiet('After'),
                ],
              ),
              Align(
                alignment: Alignment.centerRight,
                child: TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Close')),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _pick(String k) {
    final f = _files[k];
    // Left to the app, a gap that is filled is filled the way all are.
    final inUse = k == (widget.gap['how'] ?? (widget.gap['filled'] == true ? widget.s.model?.gapWay : null));
    return Column(
      key: ValueKey('pick-$k'),
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(inUse ? '${gapNames[k]}  (in use)' : gapNames[k]!, style: const TextStyle(fontSize: 14, fontWeight: FontWeight.w600)),
        const SizedBox(height: 6),
        ConstrainedBox(
          // As much as the window leaves beside the rest.
          constraints: BoxConstraints(maxHeight: math.max(140, math.min(420, MediaQuery.sizeOf(context).height - 330))),
          child: AspectRatio(
            aspectRatio: _aspect,
            child: ClipRRect(
              borderRadius: BorderRadius.circular(4),
              child: Stack(
                fit: StackFit.expand,
                children: [
                  ColoredBox(color: Tone.ridge),
                  if (f != null) Image.file(File(f), fit: BoxFit.cover, gaplessPlayback: true, errorBuilder: (_, _, _) => const SizedBox.shrink()),
                  if (_looking) const Center(child: SizedBox.square(dimension: 22, child: CircularProgressIndicator(strokeWidth: 2))),
                ],
              ),
            ),
          ),
        ),
        const SizedBox(height: 8),
        SmallButton('Use this', () => _use(k)),
      ],
    );
  }
}
