/// On a phone, points and keyframes are changed right in their panel, with the picture and the
/// lane in view: the playhead says which one.
library;

import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import 'ease.dart';
import 'engine.dart';
import 'session.dart';
import 'style.dart';
import 'timing_editor.dart' show NumberField;

/// Where in [list] the playhead stands, the nearest within half a photo, or -1.
int atPlayhead(List<Json> list, double photo) {
  var (best, far) = (-1, 0.5);
  for (final (i, p) in list.indexed) {
    final d = (num_(p['f']) - photo).abs();
    if (d <= far) (best, far) = (i, d);
  }
  return best;
}

/// The point of the Timing lane at the playhead.
class PointCard extends StatelessWidget {
  const PointCard(this.s, {super.key});
  final Session s;
  static const _speeds = [0.25, 0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0, 8.0];

  @override
  Widget build(BuildContext context) {
    final m = s.model!;
    final list = [for (final p in m.speed['points'] as List) Map<String, dynamic>.from(p as Map)];
    void save(List<Json> l) {
      l.sort((a, b) => num_(a['f']).compareTo(num_(b['f'])));
      s.edit({
        'speed': {'enabled': true, 'points': l},
      }, label: 'timing');
      s.settle();
    }

    return _Card(
      s,
      list,
      name: 'point',
      eases: eases,
      save: save,
      says: (p) => times(num_(p['speed'], 1)),
      add: () {
        final f = s.status.value.photo.roundToDouble().clamp(m.from.toDouble(), m.to - 1.0);
        // It starts at the speed the curve has there, so adding it changes nothing yet.
        final c = s.curves?.speed;
        final v = c == null || c.isEmpty ? 1.0 : c[(f / math.max(1, m.count - 1) * (c.length - 1)).round().clamp(0, c.length - 1)];
        save([
          ...list,
          {'f': f, 'speed': v.clamp(0.05, 20.0)},
        ]);
        s.seekPhoto(f);
      },
      value: (i) {
        final now = num_(list[i]['speed'], 1);
        void set(double v) => save([...list]..[i] = {...list[i], 'speed': v});
        return Combo<double>(
          tip: 'The speed from this point on',
          label: Text(times(now), style: _chip),
          lines: [
            for (final v in _speeds) (value: v, child: Text(times(v)), on: (v - now).abs() < 0.005),
            (value: -1, child: const Text('Another speed'), on: false),
          ],
          onPicked: (v) async {
            if (v > 0) return set(v);
            final typed = await askNumber(context, 'Speed', now, digits: 2, suffix: 'x');
            if (typed != null) set(typed.clamp(0.05, 20.0));
          },
        );
      },
    );
  }
}

/// The keyframe of the Framing lane at the playhead.
class KeyCard extends StatefulWidget {
  const KeyCard(this.s, {super.key});
  final Session s;
  @override
  State<KeyCard> createState() => _KeyCardState();
}

class _KeyCardState extends State<KeyCard> {
  /// Which part of the view the slider changes.
  String _part = 'yaw';
  static String _deg(double v) => '${v.toStringAsFixed(1)}°';
  static final _parts = <String, (String, double, double, String Function(double))>{
    'yaw': ('Sideways', -180, 180, _deg),
    'pitch': ('Up, down', -90, 90, _deg),
    'roll': ('Tilt', -180, 180, _deg),
    'zoom': ('Zoom', -3, 3, (v) => times(exp2(v))),
  };

  @override
  Widget build(BuildContext context) {
    final s = widget.s;
    final list = [for (final k in s.model!.keys) Map<String, dynamic>.from(k)];
    void save(List<Json> l) => s.edit({'keys': l..sort((a, b) => num_(a['f']).compareTo(num_(b['f'])))}, label: 'keyframes');
    return _Card(
      s,
      list,
      name: 'keyframe',
      eases: keyEases,
      save: (l) {
        save(l);
        s.settle();
      },
      says: (k) => '${_deg(num_(k['yaw']))}, ${_deg(num_(k['pitch']))}',
      add: () => s.run('key_here'),
      here: ('Use this view', Icons.center_focus_strong_outlined),
      below: (i) {
        final (label, min, max, show) = _parts[_part]!;
        return Padding(
          padding: const EdgeInsets.only(top: 8),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Choice<String>({for (final e in _parts.entries) e.key: e.value.$1}, _part, (k) => setState(() => _part = k)),
              Dial(
                label: label,
                value: num_(list[i][_part]).clamp(min, max),
                min: min,
                max: max,
                reset: 0,
                show: show,
                onChanged: (v) => save([...list]..[i] = {...list[i], _part: v}),
                onEnd: s.settle,
              ),
            ],
          ),
        );
      },
    );
  }
}

/// Asks for a number in a small window. Null when it is left.
Future<double?> askNumber(BuildContext context, String title, double now, {int digits = 0, String? suffix}) {
  final text = now.toStringAsFixed(digits);
  final c = TextEditingController(text: text)..selection = TextSelection(baseOffset: 0, extentOffset: text.length);
  return showDialog<double>(
    context: context,
    builder: (d) {
      void done() => Navigator.pop(d, double.tryParse(c.text.replaceAll(',', '.')));
      return AlertDialog(
        title: Text(title),
        content: TextField(
          controller: c,
          autofocus: true,
          keyboardType: const TextInputType.numberWithOptions(decimal: true),
          inputFormatters: NumberField.only,
          decoration: InputDecoration(suffixText: suffix),
          onSubmitted: (_) => done(),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(d), child: const Text('Cancel')),
          FilledButton(onPressed: done, child: const Text('Set')),
        ],
      );
    },
  );
}

final _chip = digits.copyWith(fontSize: 13);

class _Card extends StatefulWidget {
  const _Card(this.s, this.list, {required this.name, required this.eases, required this.save, required this.says, required this.add, this.value, this.below, this.here});
  final Session s;
  final List<Json> list;
  final String name;
  final Map<String?, String> eases;
  final ValueChanged<List<Json>> save;

  /// What a point sets, in a few letters.
  final String Function(Json p) says;
  final VoidCallback add;

  /// The combo for the value itself, and what goes under the row.
  final Widget Function(int i)? value, below;

  /// What the button does on a point, instead of adding one.
  final (String, IconData)? here;

  @override
  State<_Card> createState() => _CardState();
}

/// One row, always the same height: between two points it shows the
/// one that counts there, and while the video plays it stays as it was.
class _CardState extends State<_Card> {
  double _photo = 0;

  /// Where the playhead was when it was sent elsewhere. Until it gets there, the row is there already.
  double? _left;
  void _go(double f) {
    setState(() {
      _left = s.status.value.photo;
      _photo = f;
    });
    s.seekPhoto(f);
  }

  Session get s => widget.s;
  List<Json> get list => widget.list;

  @override
  Widget build(BuildContext context) => ValueListenableBuilder(
    valueListenable: s.status,
    builder: (context, st, _) {
      final still = !st.playing && !st.recording;
      if (st.photo != _left) _left = null;
      if (still && _left == null) _photo = st.photo;
      final here = atPlayhead(list, _photo);
      final i = here >= 0 ? here : math.max(0, list.lastIndexWhere((p) => num_(p['f']) <= _photo));
      final name = widget.name;
      final (label, icon) = here >= 0 && widget.here != null ? widget.here! : ('Add a $name here', Icons.add);
      return IgnorePointer(
        ignoring: !still,
        child: Opacity(
          opacity: still ? 1 : 0.45,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              FittedBox(
                fit: BoxFit.scaleDown,
                alignment: Alignment.centerLeft,
                child: Row(
                  spacing: 5,
                  children: [
                    _Do(label, icon, here >= 0 && widget.here == null ? null : widget.add),
                    if (list.isEmpty)
                      Padding(padding: const EdgeInsets.only(left: 6), child: Quiet('No ${name}s yet'))
                    else ...[
                      _which(i, here >= 0),
                      ?widget.value?.call(i),
                      _where(i),
                      _ramp(i),
                      Combo<bool>(
                        tip: 'Delete',
                        arrow: false,
                        label: Icon(Icons.delete_outline, size: 18, color: Tone.snow),
                        lines: [
                          (value: false, child: const Text('Delete this one'), on: false),
                          if (list.length > 1) (value: true, child: Text('Delete all ${list.length}'), on: false),
                        ],
                        onPicked: (all) {
                          final n = list.length;
                          widget.save(all ? [] : ([...list]..removeAt(i)));
                          if (all) s.notice.value = '$n ${name}s deleted. Undo brings them back.';
                        },
                      ),
                    ],
                  ],
                ),
              ),
              if (list.isNotEmpty) ?widget.below?.call(i),
            ],
          ),
        ),
      );
    },
  );

  Widget _which(int i, bool here) => Combo<int>(
    tip: 'Go to another ${widget.name}',
    label: Text('${i + 1}/${list.length}', style: _chip.copyWith(color: here ? Tone.lamp : null)),
    lines: [
      for (final (k, p) in list.indexed) (value: k, child: Text('${k + 1}.  photo ${num_(p['f']).round() + 1},  ${widget.says(p)}'), on: k == i),
    ],
    onPicked: (k) => _go(num_(list[k]['f'])),
  );

  /// The photo it is on. The playhead goes along when it moves.
  Widget _where(int i) {
    final m = s.model!;
    final f = num_(list[i]['f']);
    // Never past its neighbours.
    final lo = i > 0 ? num_(list[i - 1]['f']) + 1 : m.from.toDouble();
    final hi = i + 1 < list.length ? num_(list[i + 1]['f']) - 1 : m.to - 1.0;
    void move(double to) {
      if (hi < lo) return;
      final f = to.roundToDouble().clamp(lo, hi);
      _go(f);
      widget.save([...list]..[i] = {...list[i], 'f': f});
    }

    // The photos around it, as far as the neighbours let it go.
    final now = f.round(), head = _photo.round();
    final near = [for (var k = now - 3; k <= now + 3; k++) if (k == now || k >= lo && k <= hi) k];
    return Combo<int>(
      tip: 'The photo it is on',
      label: Text('Photo ${now + 1}', style: _chip),
      lines: [
        if (!near.contains(head) && head >= lo && head <= hi) (value: head, child: Text('${head + 1}, at the playhead'), on: false),
        for (final k in near) (value: k, child: Text('${k + 1}'), on: k == now),
        (value: -1, child: const Text('Another photo'), on: false),
      ],
      onPicked: (v) async {
        if (v == now) return;
        if (v >= 0) return move(v.toDouble());
        final typed = await askNumber(context, 'Photo ${math.min(now, lo.ceil()) + 1} to ${math.max(now, hi.floor()) + 1}', now + 1);
        if (typed != null && mounted) move(typed - 1);
      },
    );
  }

  /// How it gets to the next one. The last has nothing to go to.
  Widget _ramp(int i) {
    final last = i == list.length - 1;
    final now = list[i]['ease'] as String?;
    return Combo<(String?,)>(
      tip: last ? 'The last one counts to the end' : 'How it gets to the next one',
      label: EaseIcon(now, last: last, color: last ? null : Tone.snow),
      lines: [
        for (final e in widget.eases.entries)
          (
            value: (e.key,),
            child: Row(
              children: [
                EaseIcon(e.key, color: e.key == now ? Tone.lamp : null),
                const SizedBox(width: 10),
                Text(e.value),
              ],
            ),
            on: e.key == now,
          ),
      ],
      onPicked: last
          ? null
          : (v) {
              final p = {...list[i]};
              v.$1 == null ? p.remove('ease') : p['ease'] = v.$1;
              widget.save([...list]..[i] = p);
            },
    );
  }
}

/// A button with only its icon, as tall as the combos.
class _Do extends StatelessWidget {
  const _Do(this.tip, this.icon, this.onPressed);
  final String tip;
  final IconData icon;
  final VoidCallback? onPressed;

  @override
  Widget build(BuildContext context) => Tooltip(
    message: tip,
    child: Material(
      color: onPressed == null ? Colors.transparent : Tone.ridge,
      borderRadius: BorderRadius.circular(5),
      child: InkWell(
        borderRadius: BorderRadius.circular(5),
        onTap: onPressed,
        child: SizedBox.square(dimension: 38, child: Icon(icon, size: 19, color: onPressed == null ? Tone.ridge : Tone.lamp)),
      ),
    ),
  );
}
