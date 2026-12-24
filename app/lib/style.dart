/// Colours, type and the few controls shared by all panels.
library;

import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'device.dart' show onPhone;

/// The app's colours: Night, or Day for bright rooms.
enum Palette {
  night([0xFF171B22, 0xFF1F252E, 0xFF2B333F, 0xFF8D99AA, 0xFFE9EDF2, 0xFFF3AE4B, 0xFF63CFA0, 0xFF91A4F2, 0xFFEF6F61]),
  day([0xFFE9ECF1, 0xFFF8F9FB, 0xFFD3D9E1, 0xFF56606E, 0xFF161C26, 0xFFC0710A, 0xFF17805A, 0xFF4356BE, 0xFFC0392B]);

  const Palette(this.c);
  final List<int> c;
}

/// The colours chosen. Changing it redraws everything.
final palette = ValueNotifier(Palette.night);

/// Named after what they show: the night outside, and the things in it.
abstract final class Tone {
  static List<int> get _c => palette.value.c;
  static Color get dusk => Color(_c[0]); // window
  static Color get slate => Color(_c[1]); // panels
  static Color get ridge => Color(_c[2]); // raised, borders
  static Color get fog => Color(_c[3]); // quiet text
  static Color get snow => Color(_c[4]); // text
  static Color get lamp => Color(_c[5]); // playhead, main action
  static Color get aurora => Color(_c[6]); // light and sky
  static Color get twilight => Color(_c[7]); // camera moves
  static Color get brake => Color(_c[8]); // excluded, recording
  static bool get day => palette.value == Palette.day;
}

/// A button that switches between Night and Day colours.
class PaletteButton extends StatelessWidget {
  const PaletteButton({super.key});
  @override
  Widget build(BuildContext context) => IconButton(
    tooltip: Tone.day ? 'Night colours' : 'Day colours',
    onPressed: () => palette.value = Tone.day ? Palette.night : Palette.day,
    // Rarely used, so it stays quiet until pointed at.
    icon: Icon(Tone.day ? Icons.dark_mode_outlined : Icons.light_mode_outlined, size: 18, color: Tone.fog.withValues(alpha: 0.7)),
  );
}

/// What each control on a game controller does.
const padGuide = [
  ('Left stick', 'Turn'),
  ('Right stick', 'Aim finely'),
  ('Triggers', 'Zoom out and in'),
  ('A', 'Record or stop'),
  ('X', 'Play or pause'),
  ('Y', 'Add keyframe'),
  ('B', 'Cancel the new view'),
  ('Menu', 'Recentre'),
  ('LB and RB', 'Half or double speed'),
  ('D-pad', 'Photo before or after'),
];

/// The key held for shortcuts, and for picking one more: Ctrl, or its like on a Mac.
String get ctrlKey => defaultTargetPlatform == TargetPlatform.macOS ? '⌘' : 'Ctrl';

/// The key's name at the end of a hint, such as ` (Ctrl+Z)`. A Mac may have another key for it,
/// [mac]. Nothing where there is no keyboard.
String shortcut(String key, {bool ctrl = false, String? mac}) {
  if (onPhone) return '';
  if (defaultTargetPlatform == TargetPlatform.macOS) return ' (${mac ?? (ctrl ? '$ctrlKey$key' : key)})';
  return ' (${ctrl ? '$ctrlKey+$key' : key})';
}

/// Text on the main colour.
Color get onLamp => Tone.day ? Colors.white : const Color(0xFF2A1C05);

ThemeData appTheme() {
  final scheme = (Tone.day ? ColorScheme.light : ColorScheme.dark)(
    primary: Tone.lamp,
    onPrimary: onLamp,
    secondary: Tone.twilight,
    surface: Tone.slate,
    onSurface: Tone.snow,
    error: Tone.brake,
    outline: Tone.ridge,
  );
  final base = ThemeData(colorScheme: scheme, scaffoldBackgroundColor: Tone.dusk, visualDensity: VisualDensity.compact);
  return base.copyWith(
    textTheme: base.textTheme.apply(bodyColor: Tone.snow, displayColor: Tone.snow),
    dividerTheme: DividerThemeData(color: Tone.ridge, space: 1),
    switchTheme: SwitchThemeData(
      thumbColor: WidgetStateProperty.resolveWith((s) => s.contains(WidgetState.selected) ? onLamp : (Tone.day ? Colors.white : Tone.snow)),
      trackColor: WidgetStateProperty.resolveWith((s) => s.contains(WidgetState.selected) ? Tone.lamp : Tone.ridge),
      trackOutlineColor: WidgetStateProperty.resolveWith((s) => s.contains(WidgetState.selected) ? Tone.lamp : Tone.fog),
    ),
    tooltipTheme: const TooltipThemeData(waitDuration: Duration(milliseconds: 500)),
    snackBarTheme: SnackBarThemeData(
      backgroundColor: Tone.ridge,
      contentTextStyle: TextStyle(color: Tone.snow),
      actionTextColor: Tone.day ? Tone.snow : Tone.lamp,
      closeIconColor: Tone.fog,
      behavior: SnackBarBehavior.floating,
    ),
    dialogTheme: DialogThemeData(
      backgroundColor: Tone.slate,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.all(Radius.circular(10))),
    ),
  );
}

final digits = TextStyle(fontFeatures: [FontFeature.tabularFigures()]);
TextStyle get quiet => TextStyle(color: Tone.fog, fontSize: 12.5, height: 1.35);

String clock(double seconds) {
  final s = seconds.isFinite ? seconds : 0.0;
  final m = s ~/ 60;
  return '$m:${(s % 60).toStringAsFixed(1).padLeft(4, '0')}';
}

String times(double v) => '${v.toStringAsFixed(v < 1 ? 2 : 1)}x';

/// A titled part of a side panel.
class Part extends StatelessWidget {
  const Part(this.title, this.children, {super.key, this.trailing});
  final String title;
  final List<Widget> children;
  final Widget? trailing;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.fromLTRB(16, 14, 16, 10),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          children: [
            Expanded(
              child: Text(title, style: const TextStyle(fontSize: 14, fontWeight: FontWeight.w600)),
            ),
            ?trailing,
          ],
        ),
        const SizedBox(height: 6),
        ...children,
      ],
    ),
  );
}

/// A labelled slider. Double-click on the label goes back to [reset].
class Dial extends StatelessWidget {
  const Dial({super.key, required this.label, required this.value, required this.onChanged, this.onEnd, this.min = 0, this.max = 1, this.reset, this.show, this.divisions});
  final String label;
  final double value, min, max;
  final double? reset;
  final int? divisions;
  final String Function(double)? show;
  final ValueChanged<double>? onChanged;
  final VoidCallback? onEnd;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      GestureDetector(
        onDoubleTap: reset == null || onChanged == null
            ? null
            : () {
                onChanged!(reset!);
                onEnd?.call();
              },
        child: Padding(
          padding: const EdgeInsets.only(top: 6),
          child: Row(
            children: [
              Expanded(child: Text(label, style: const TextStyle(fontSize: 13))),
              Text(show?.call(value) ?? '${(value * 100).round()}%', style: quiet.merge(digits)),
            ],
          ),
        ),
      ),
      SizedBox(
        height: 26,
        child: SpokenSlider(
          label: label,
          value: value.clamp(min, max),
          min: min,
          max: max,
          divisions: divisions,
          onChanged: onChanged,
          onEnd: onEnd,
          show: show ?? (v) => '${(v * 100).round()}%',
        ),
      ),
    ],
  );
}

/// A slider that fills from zero, works with arrow keys and describes itself to screen
/// readers. Flutter's own keeps an overlay open that breaks the accessibility tree on
/// Windows.
class SpokenSlider extends StatefulWidget {
  const SpokenSlider({super.key, required this.label, required this.value, required this.min, required this.max, required this.show, this.onChanged, this.onEnd, this.divisions});
  final String label;
  final double value, min, max;
  final int? divisions;
  final String Function(double) show;
  final ValueChanged<double>? onChanged;
  final VoidCallback? onEnd;
  @override
  State<SpokenSlider> createState() => _SpokenSliderState();
}

class _SpokenSliderState extends State<SpokenSlider> {
  static final _inset = 10.0;
  bool _focused = false;

  double _snap(double v) {
    final w = widget;
    if (w.divisions case final n?) v = w.min + ((v - w.min) / (w.max - w.min) * n).round() / n * (w.max - w.min);
    return v.clamp(w.min, w.max);
  }

  void _go(double x, double width) => widget.onChanged!(_snap(widget.min + ((x - _inset) / math.max(1, width - 2 * _inset)).clamp(0.0, 1.0) * (widget.max - widget.min)));

  void _step(int by) {
    widget.onChanged!(_next(by));
    widget.onEnd?.call();
  }

  double _next(int by) => _snap(widget.value + by * (widget.max - widget.min) / (widget.divisions ?? 50));

  @override
  Widget build(BuildContext context) {
    final w = widget;
    final on = w.onChanged != null;
    return Semantics(
      slider: true,
      enabled: on,
      label: w.label,
      value: w.show(w.value),
      increasedValue: w.show(_next(1)),
      decreasedValue: w.show(_next(-1)),
      onIncrease: on ? () => _step(1) : null,
      onDecrease: on ? () => _step(-1) : null,
      child: Focus(
        canRequestFocus: on,
        onFocusChange: (v) => setState(() => _focused = v),
        onKeyEvent: (_, e) {
          final by = switch (e.logicalKey) {
            LogicalKeyboardKey.arrowRight || LogicalKeyboardKey.arrowUp => 1,
            LogicalKeyboardKey.arrowLeft || LogicalKeyboardKey.arrowDown => -1,
            _ => 0,
          };
          if (by == 0 || e is KeyUpEvent || !on) return KeyEventResult.ignored;
          _step(by);
          return KeyEventResult.handled;
        },
        child: LayoutBuilder(
          builder: (context, c) => GestureDetector(
            excludeFromSemantics: true,
            behavior: HitTestBehavior.opaque,
            onTapUp: on
                ? (d) {
                    _go(d.localPosition.dx, c.maxWidth);
                    w.onEnd?.call();
                  }
                : null,
            onHorizontalDragStart: on ? (d) => _go(d.localPosition.dx, c.maxWidth) : null,
            onHorizontalDragUpdate: on ? (d) => _go(d.localPosition.dx, c.maxWidth) : null,
            onHorizontalDragEnd: on ? (_) => w.onEnd?.call() : null,
            child: CustomPaint(
              size: Size(c.maxWidth, 26),
              painter: _Track((w.value - w.min) / (w.max - w.min), w.min < 0 && w.max > 0 ? -w.min / (w.max - w.min) : 0, _focused, _inset),
            ),
          ),
        ),
      ),
    );
  }
}

class _Track extends CustomPainter {
  _Track(this.at, this.zero, this.focused, this.inset);
  final double at, zero, inset;
  final bool focused;

  @override
  void paint(Canvas canvas, Size size) {
    final y = size.height / 2;
    double x(double v) => inset + v.clamp(0.0, 1.0) * (size.width - 2 * inset);
    final pen = Paint()
      ..strokeWidth = 3
      ..strokeCap = StrokeCap.round;
    canvas.drawLine(Offset(x(0), y), Offset(x(1), y), pen..color = Tone.ridge);
    canvas.drawLine(Offset(x(zero), y), Offset(x(at), y), pen..color = Tone.lamp);
    if (zero > 0) canvas.drawRect(Rect.fromCenter(center: Offset(x(zero), y), width: 2, height: 9), Paint()..color = Tone.fog);
    if (focused) canvas.drawCircle(Offset(x(at), y), 10, Paint()..color = Tone.lamp.withValues(alpha: 0.35));
    canvas.drawCircle(Offset(x(at), y), 6, Paint()..color = Tone.snow);
  }

  @override
  bool shouldRepaint(_Track o) => at != o.at || zero != o.zero || focused != o.focused;
}

class Toggle extends StatelessWidget {
  const Toggle(this.label, this.value, this.onChanged, {super.key, this.note});
  final String label;
  final String? note;
  final bool value;
  final ValueChanged<bool> onChanged;

  @override
  Widget build(BuildContext context) => MergeSemantics(
    child: InkWell(
      onTap: () => onChanged(!value),
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 4),
        child: Row(
          children: [
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(label, style: const TextStyle(fontSize: 13)),
                  if (note != null) Text(note!, style: quiet),
                ],
              ),
            ),
            const SizedBox(width: 8),
            SizedBox(
              height: 28,
              child: FittedBox(
                child: Switch(value: value, onChanged: onChanged),
              ),
            ),
          ],
        ),
      ),
    ),
  );
}

/// One choice out of a few.
class Choice<T> extends StatelessWidget {
  const Choice(this.options, this.value, this.onChanged, {super.key});
  final Map<T, String> options;
  final T value;
  final ValueChanged<T> onChanged;

  @override
  Widget build(BuildContext context) => _chips(options, (k) => k == value, onChanged);
}

Widget _chips<T>(Map<T, String> options, bool Function(T) isOn, ValueChanged<T> tap) => Wrap(
  spacing: 6,
  runSpacing: 6,
  children: [
    for (final o in options.entries)
      Semantics(
        selected: isOn(o.key),
        button: true,
        child: Material(
          color: isOn(o.key) ? Tone.lamp : Tone.ridge,
          borderRadius: BorderRadius.circular(5),
          child: InkWell(
            borderRadius: BorderRadius.circular(5),
            onTap: () => tap(o.key),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
              child: Text(
                o.value,
                style: TextStyle(fontSize: 12.5, color: isOn(o.key) ? const Color(0xFF2A1C05) : Tone.snow, fontWeight: isOn(o.key) ? FontWeight.w600 : FontWeight.w400),
              ),
            ),
          ),
        ),
      ),
  ],
);

class Quiet extends StatelessWidget {
  const Quiet(this.text, {super.key});
  final String text;
  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 4),
    child: Text(text, style: quiet),
  );
}

/// The marker of the timeline, for going to a moment.
class PlayheadIcon extends StatelessWidget {
  const PlayheadIcon({super.key, this.size = 17});
  final double size;
  @override
  Widget build(BuildContext context) => CustomPaint(size: Size.square(size), painter: _Marker(Tone.lamp));
}

class _Marker extends CustomPainter {
  _Marker(this.color);
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final (w, h) = (size.width, size.height);
    final p = Paint()
      ..color = color
      ..strokeWidth = w * 0.1;
    canvas.drawPath(
      Path()
        ..moveTo(w * 0.18, h * 0.1)
        ..lineTo(w * 0.82, h * 0.1)
        ..lineTo(w * 0.5, h * 0.5)
        ..close(),
      p,
    );
    canvas.drawLine(Offset(w * 0.5, h * 0.4), Offset(w * 0.5, h * 0.95), p);
  }

  @override
  bool shouldRepaint(_Marker o) => o.color != color;
}

/// A button with the timeline's marker: goes to that moment.
class GoButton extends StatelessWidget {
  const GoButton(this.label, this.onPressed, {super.key});
  final String label;
  final VoidCallback onPressed;
  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    label: label,
    child: InkResponse(
      radius: 18,
      onTap: onPressed,
      child: const SizedBox.square(dimension: 32, child: Center(child: PlayheadIcon())),
    ),
  );
}

/// An icon button for scrolling lists. No tooltip, because its overlay breaks the
/// accessibility tree on Windows when it scrolls away. Screen readers get the label.
class ListIcon extends StatelessWidget {
  const ListIcon(this.icon, this.label, this.onPressed, {super.key, this.color});
  final IconData icon;
  final String label;
  final Color? color;
  final VoidCallback onPressed;
  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    label: label,
    child: Tooltip(
      message: label,
      excludeFromSemantics: true,
      child: InkResponse(
        radius: 18,
        onTap: onPressed,
        child: SizedBox.square(dimension: 32, child: Icon(icon, size: 17, color: color ?? Tone.fog)),
      ),
    ),
  );
}

class SmallButton extends StatelessWidget {
  const SmallButton(this.label, this.onPressed, {super.key, this.icon});
  final String label;
  final IconData? icon;
  final VoidCallback? onPressed;
  @override
  Widget build(BuildContext context) {
    final style = OutlinedButton.styleFrom(
      foregroundColor: Tone.snow,
      side: BorderSide(color: Tone.ridge),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(5)),
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
      textStyle: const TextStyle(fontSize: 12.5),
    );
    return icon == null
        ? OutlinedButton(style: style, onPressed: onPressed, child: Text(label))
        : OutlinedButton.icon(style: style, onPressed: onPressed, icon: Icon(icon, size: 16), label: Text(label));
  }
}

/// The app's name: Open light, Timelapser bold.
class Wordmark extends StatelessWidget {
  const Wordmark({super.key, this.size = 30});
  final double size;

  @override
  Widget build(BuildContext context) => Semantics(
    label: 'Open Timelapser',
    excludeSemantics: true,
    child: Text.rich(
      TextSpan(
        children: [
          TextSpan(
            text: 'Open ',
            style: TextStyle(fontWeight: FontWeight.w300, color: Theme.of(context).colorScheme.onSurface.withValues(alpha: 0.8)),
          ),
          const TextSpan(
            text: 'Timelapser',
            style: TextStyle(fontWeight: FontWeight.w700),
          ),
        ],
      ),
      style: TextStyle(fontSize: size, letterSpacing: -0.3),
    ),
  );
}

/// One line of a list that opens from a button.
typedef Line<T> = ({T value, Widget child, bool on});

/// Opens a list right at the button [context] belongs to: under it, or over it where there is
/// more room. It is there at once, with the line that is on in view.
Future<T?> pickLine<T>(BuildContext context, List<Line<T>> lines) {
  final nav = Navigator.of(context);
  final box = context.findRenderObject()! as RenderBox;
  final at = box.localToGlobal(Offset.zero, ancestor: nav.overlay!.context.findRenderObject()) & box.size;
  const high = 42.0;
  return nav.push(
    RawDialogRoute<T>(
      barrierDismissible: true,
      barrierLabel: 'Close the list',
      barrierColor: Colors.transparent,
      transitionDuration: const Duration(milliseconds: 90),
      transitionBuilder: (_, a, _, child) => FadeTransition(opacity: a, child: child),
      pageBuilder: (context, _, _) {
        final safe = MediaQuery.paddingOf(context);
        final all = MediaQuery.sizeOf(context);
        final under = all.height - safe.bottom - at.bottom - 12, over = at.top - safe.top - 12;
        final wanted = lines.length * high + 8;
        final down = under >= math.min(wanted, 5 * high) || under >= over;
        final tall = math.min(wanted, math.min(down ? under : over, 9 * high + 8));
        final on = lines.indexWhere((l) => l.on);
        return CustomSingleChildLayout(
          delegate: _AtButton(at, down, tall),
          child: Material(
            color: Tone.ridge,
            elevation: 6,
            borderRadius: BorderRadius.circular(6),
            clipBehavior: Clip.antiAlias,
            child: SingleChildScrollView(
              controller: ScrollController(initialScrollOffset: ((on + 0.5) * high - tall / 2).clamp(0, math.max(0, wanted - tall)).toDouble()),
              padding: const EdgeInsets.symmetric(vertical: 4),
              child: IntrinsicWidth(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    for (final l in lines)
                      Semantics(
                        selected: l.on,
                        button: true,
                        child: InkWell(
                          onTap: () => Navigator.pop(context, l.value),
                          child: Container(
                            height: high,
                            constraints: const BoxConstraints(minWidth: 84),
                            padding: const EdgeInsets.symmetric(horizontal: 14),
                            alignment: Alignment.centerLeft,
                            child: DefaultTextStyle.merge(
                              style: digits.copyWith(fontSize: 14, color: l.on ? Tone.lamp : Tone.snow),
                              child: l.child,
                            ),
                          ),
                        ),
                      ),
                  ],
                ),
              ),
            ),
          ),
        );
      },
    ),
  );
}

class _AtButton extends SingleChildLayoutDelegate {
  _AtButton(this.at, this.down, this.tall);
  final Rect at;
  final bool down;
  final double tall;

  @override
  BoxConstraints getConstraintsForChild(BoxConstraints c) => BoxConstraints(maxWidth: math.min(300, c.maxWidth - 16), maxHeight: tall);

  @override
  Offset getPositionForChild(Size size, Size child) => Offset(at.left.clamp(8.0, math.max(8.0, size.width - child.width - 8)), down ? at.bottom + 4 : at.top - 4 - child.height);

  @override
  bool shouldRelayout(_AtButton o) => o.at != at || o.down != down || o.tall != tall;
}

/// The text of a combo.
final digitsAt13 = digits.copyWith(fontSize: 13);

/// A value, or an icon, that opens a list of others.
class Combo<T> extends StatelessWidget {
  const Combo({super.key, required this.tip, required this.label, required this.lines, required this.onPicked, this.arrow = true, this.plain = false});
  final String tip;
  final Widget label;
  final List<Line<T>> lines;

  /// Null when there is nothing to choose.
  final ValueChanged<T>? onPicked;

  /// With the little arrow, and without a background.
  final bool arrow, plain;

  @override
  Widget build(BuildContext context) => Tooltip(
    message: tip,
    child: Material(
      color: plain ? Colors.transparent : Tone.ridge,
      borderRadius: BorderRadius.circular(5),
      child: InkWell(
        borderRadius: BorderRadius.circular(5),
        onTap: onPicked == null
            ? null
            : () async {
                final v = await pickLine(context, lines);
                if (v != null) onPicked!(v);
              },
        child: Container(
          height: 38,
          padding: EdgeInsets.only(left: 9, right: arrow ? 2 : 9),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Flexible(child: label),
              if (arrow) Icon(Icons.arrow_drop_down, size: 18, color: onPicked == null ? Colors.transparent : Tone.fog),
            ],
          ),
        ),
      ),
    ),
  );
}
