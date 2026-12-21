/// Exact values for the Timing lane: every point, its speed, and how it gets to the next.
library;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'engine.dart';
import 'session.dart';
import 'style.dart';

/// How the speed travels from a point to the next. Null follows the lane's default.
const eases = <String?, String>{null: 'Lane default', 'smooth': 'Smooth curve', 'linear': 'Straight', 'in': 'Slow start', 'out': 'Slow end', 'block': 'Block', 'hold': 'Jump'};

/// Points that hold their speed are drawn square on the lane.
bool isBlock(Json p, bool steps) {
  final e = p['ease'] as String?;
  return e == 'block' || e == 'hold' || (e == null && steps);
}

class TimingEditor extends StatefulWidget {
  const TimingEditor(this.s, {super.key});
  final Session s;

  @override
  State<TimingEditor> createState() => _TimingEditorState();
}

class _TimingEditorState extends State<TimingEditor> {
  Session get s => widget.s;
  Json get speed => s.model!.speed;
  List<Json> get points => [for (final p in speed['points'] as List) Map<String, dynamic>.from(p as Map)];

  void _save(List<Json> pts) {
    pts.sort((a, b) => num_(a['f']).compareTo(num_(b['f'])));
    s.edit({
      'speed': {'enabled': true, 'points': pts},
    }, label: 'timing');
    s.settle();
    setState(() {});
  }

  void _change(int i, String k, Object? v) {
    final pts = points;
    if (v == null) {
      pts[i].remove(k);
    } else {
      pts[i][k] = v;
    }
    _save(pts);
  }

  void _add() {
    final m = s.model!;
    final f = s.status.value.photo.roundToDouble().clamp(m.from.toDouble(), (m.to - 1).toDouble());
    final pts = points..removeWhere((p) => (num_(p['f']) - f).abs() < 0.5);
    _save(pts..add({'f': f, 'speed': 1.0}));
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: s,
    builder: (context, _) {
      final m = s.model;
      if (m == null) return const SizedBox();
      final pts = points;
      final steps = speed['steps'] == true;
      return Dialog(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 620, maxHeight: 640),
          child: Padding(
            padding: const EdgeInsets.all(22),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              mainAxisSize: MainAxisSize.min,
              children: [
                const Text('Timing', style: TextStyle(fontSize: 20, fontWeight: FontWeight.w600)),
                const Quiet('Each point sets the speed from its photo on. The last column says how it gets to the next point.'),
                const SizedBox(height: 10),
                Row(
                  children: [
                    const Text('Between points, unless set', style: TextStyle(fontSize: 13)),
                    const SizedBox(width: 10),
                    Choice<bool>(const {false: 'Smooth curve', true: 'Block'}, steps, (v) {
                      s.edit({
                        'speed': {'steps': v},
                      });
                      setState(() {});
                    }),
                  ],
                ),
                const SizedBox(height: 12),
                if (pts.isEmpty) const Quiet('No points yet: the video runs at one speed.'),
                if (pts.isNotEmpty)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 4),
                    child: Row(
                      children: [
                        for (final (t, w) in const [('Photo', 90.0), ('Speed', 100.0), ('To the next point', 0.0)])
                          w == 0
                              ? Expanded(child: Text(t, style: quiet))
                              : SizedBox(
                                  width: w,
                                  child: Text(t, style: quiet),
                                ),
                        const SizedBox(width: 40),
                      ],
                    ),
                  ),
                Flexible(
                  child: ListView(
                    shrinkWrap: true,
                    children: [
                      for (final (i, p) in pts.indexed)
                        _Row(
                          key: ValueKey('${p['f']}-$i'),
                          p: p,
                          last: i == pts.length - 1,
                          min: m.from.toDouble(),
                          max: (m.to - 1).toDouble(),
                          onPhoto: (v) => _change(i, 'f', v),
                          onSpeed: (v) => _change(i, 'speed', v),
                          onEase: (v) => _change(i, 'ease', v),
                          onRemove: () => _save(points..removeAt(i)),
                        ),
                    ],
                  ),
                ),
                const SizedBox(height: 12),
                Row(
                  children: [
                    SmallButton('Add a point at the playhead', _add, icon: Icons.add),
                    const Spacer(),
                    FilledButton(onPressed: () => Navigator.pop(context), child: const Text('Done')),
                  ],
                ),
              ],
            ),
          ),
        ),
      );
    },
  );
}

class _Row extends StatelessWidget {
  const _Row({
    super.key,
    required this.p,
    required this.last,
    required this.min,
    required this.max,
    required this.onPhoto,
    required this.onSpeed,
    required this.onEase,
    required this.onRemove,
  });
  final Json p;
  final bool last;
  final double min, max;
  final ValueChanged<double> onPhoto, onSpeed;
  final ValueChanged<String?> onEase;
  final VoidCallback onRemove;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 3),
    child: Row(
      children: [
        SizedBox(
          width: 82,
          child: _Number(label: 'Photo', value: num_(p['f']) + 1, digits: 0, onDone: (v) => onPhoto((v - 1).clamp(min, max))),
        ),
        const SizedBox(width: 8),
        SizedBox(
          width: 92,
          child: _Number(label: 'Speed', value: num_(p['speed'], 1), digits: 2, suffix: 'x', onDone: (v) => onSpeed(v.clamp(0.05, 20))),
        ),
        const SizedBox(width: 8),
        Expanded(
          child: last
              ? Text('Last point: this speed to the end', style: quiet)
              : DropdownButton<String?>(
                  isExpanded: true,
                  value: p['ease'] as String?,
                  items: [
                    for (final e in eases.entries)
                      DropdownMenuItem(
                        value: e.key,
                        child: Text(e.value, style: const TextStyle(fontSize: 13)),
                      ),
                  ],
                  onChanged: onEase,
                ),
        ),
        ListIcon(Icons.close, 'Remove this point', onRemove),
      ],
    ),
  );
}

/// A number typed exactly. Applied on Enter or when leaving the field.
class _Number extends StatefulWidget {
  const _Number({required this.label, required this.value, required this.digits, required this.onDone, this.suffix});
  final String label;
  final double value;
  final int digits;
  final String? suffix;
  final ValueChanged<double> onDone;

  @override
  State<_Number> createState() => _NumberState();
}

class _NumberState extends State<_Number> {
  late final _c = TextEditingController(text: widget.value.toStringAsFixed(widget.digits));
  final _focus = FocusNode();

  @override
  void initState() {
    super.initState();
    _focus.addListener(() {
      if (!_focus.hasFocus) _apply();
    });
  }

  void _apply() {
    final v = double.tryParse(_c.text.replaceAll(',', '.'));
    if (v != null && v.isFinite && (v - widget.value).abs() > 1e-6) {
      widget.onDone(v);
    } else {
      _c.text = widget.value.toStringAsFixed(widget.digits);
    }
  }

  @override
  void dispose() {
    _c.dispose();
    _focus.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => TextField(
    controller: _c,
    focusNode: _focus,
    style: const TextStyle(fontSize: 14),
    keyboardType: const TextInputType.numberWithOptions(decimal: true),
    inputFormatters: [FilteringTextInputFormatter.allow(RegExp(r'[0-9.,]'))],
    decoration: InputDecoration(isDense: true, border: const OutlineInputBorder(), suffixText: widget.suffix, semanticCounterText: widget.label),
    onSubmitted: (_) => _apply(),
  );
}
