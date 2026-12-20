/// Colours, type and the few controls shared by all panels.
library;

import 'package:material_ui/material_ui.dart';

/// Named after what they show: the night outside, and the things in it.
abstract final class Tone {
  static const dusk = Color(0xFF171B22); // window
  static const slate = Color(0xFF1F252E); // panels
  static const ridge = Color(0xFF2B333F); // raised, borders
  static const fog = Color(0xFF8D99AA); // quiet text
  static const snow = Color(0xFFE9EDF2); // text
  static const lamp = Color(0xFFF3AE4B); // playhead, main action
  static const aurora = Color(0xFF63CFA0); // light and sky
  static const twilight = Color(0xFF91A4F2); // camera moves
  static const brake = Color(0xFFEF6F61); // excluded, recording
}

ThemeData appTheme() {
  const scheme = ColorScheme.dark(
    primary: Tone.lamp,
    onPrimary: Color(0xFF2A1C05),
    secondary: Tone.twilight,
    surface: Tone.slate,
    onSurface: Tone.snow,
    error: Tone.brake,
    outline: Tone.ridge,
  );
  final base = ThemeData(colorScheme: scheme, scaffoldBackgroundColor: Tone.dusk, visualDensity: VisualDensity.compact);
  return base.copyWith(
    textTheme: base.textTheme.apply(bodyColor: Tone.snow, displayColor: Tone.snow),
    dividerTheme: const DividerThemeData(color: Tone.ridge, space: 1),
    sliderTheme: base.sliderTheme.copyWith(
      trackHeight: 3,
      activeTrackColor: Tone.lamp,
      inactiveTrackColor: Tone.ridge,
      thumbColor: Tone.snow,
      overlayShape: const RoundSliderOverlayShape(overlayRadius: 14),
      thumbShape: const RoundSliderThumbShape(enabledThumbRadius: 6),
    ),
    tooltipTheme: const TooltipThemeData(waitDuration: Duration(milliseconds: 500)),
    snackBarTheme: const SnackBarThemeData(
      backgroundColor: Tone.ridge,
      contentTextStyle: TextStyle(color: Tone.snow),
      behavior: SnackBarBehavior.floating,
    ),
    dialogTheme: const DialogThemeData(backgroundColor: Tone.slate),
  );
}

const digits = TextStyle(fontFeatures: [FontFeature.tabularFigures()]);
const quiet = TextStyle(color: Tone.fog, fontSize: 12.5, height: 1.35);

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
        child: Slider(
          padding: const EdgeInsets.symmetric(horizontal: 6),
          value: value.clamp(min, max),
          min: min,
          max: max,
          divisions: divisions,
          onChanged: onChanged,
          onChangeEnd: (_) => onEnd?.call(),
          semanticFormatterCallback: show,
        ),
      ),
    ],
  );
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
  Widget build(BuildContext context) => Wrap(
    spacing: 6,
    runSpacing: 6,
    children: [
      for (final o in options.entries)
        Semantics(
          selected: o.key == value,
          button: true,
          child: Material(
            color: o.key == value ? Tone.lamp : Tone.ridge,
            borderRadius: BorderRadius.circular(5),
            child: InkWell(
              borderRadius: BorderRadius.circular(5),
              onTap: () => onChanged(o.key),
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
                child: Text(
                  o.value,
                  style: TextStyle(fontSize: 12.5, color: o.key == value ? const Color(0xFF2A1C05) : Tone.snow, fontWeight: o.key == value ? FontWeight.w600 : FontWeight.w400),
                ),
              ),
            ),
          ),
        ),
    ],
  );
}

class Quiet extends StatelessWidget {
  const Quiet(this.text, {super.key});
  final String text;
  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 4),
    child: Text(text, style: quiet),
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
      side: const BorderSide(color: Tone.ridge),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(5)),
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
      textStyle: const TextStyle(fontSize: 12.5),
    );
    return icon == null
        ? OutlinedButton(style: style, onPressed: onPressed, child: Text(label))
        : OutlinedButton.icon(style: style, onPressed: onPressed, icon: Icon(icon, size: 16), label: Text(label));
  }
}
