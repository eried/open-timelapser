#include "drop_target.h"

static FlMethodChannel* channel = nullptr;
static gboolean held = FALSE;

static void tell(const char* name, FlValue* what) {
  fl_method_channel_invoke_method(channel, name, what, nullptr, nullptr,
                                  nullptr);
}

static void hold(gboolean now) {
  if (now == held) {
    return;
  }
  held = now;
  g_autoptr(FlValue) what = fl_value_new_bool(now);
  tell("over", what);
}

static gboolean on_motion(GtkWidget* widget, GdkDragContext* context, gint x,
                          gint y, guint time, gpointer user_data) {
  // A text or a picture from a website is no file.
  hold(gtk_drag_dest_find_target(widget, context, nullptr) != GDK_NONE);
  return FALSE;
}

// Also called right before something is dropped.
static void on_leave(GtkWidget* widget, GdkDragContext* context, guint time,
                     gpointer user_data) {
  hold(FALSE);
}

static void on_data(GtkWidget* widget, GdkDragContext* context, gint x, gint y,
                    GtkSelectionData* data, guint info, guint time,
                    gpointer user_data) {
  g_auto(GStrv) places = gtk_selection_data_get_uris(data);
  g_autoptr(FlValue) paths = fl_value_new_list();
  for (char** p = places; p && *p; p++) {
    g_autoptr(GFile) file = g_file_new_for_uri(*p);
    g_autofree char* path = g_file_get_path(file);
    // Places on the net have no path.
    if (path && g_utf8_validate(path, -1, nullptr)) {
      fl_value_append_take(paths, fl_value_new_string(path));
    }
  }
  if (fl_value_get_length(paths) > 0) {
    tell("drop", paths);
  }
}

void drop_start(FlView* view) {
  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  channel = fl_method_channel_new(
      fl_engine_get_binary_messenger(fl_view_get_engine(view)),
      "opentimelapser/drop", FL_METHOD_CODEC(codec));

  GtkWidget* widget = GTK_WIDGET(view);
  gtk_drag_dest_set(
      widget,
      static_cast<GtkDestDefaults>(GTK_DEST_DEFAULT_MOTION |
                                   GTK_DEST_DEFAULT_DROP),
      nullptr, 0,
      static_cast<GdkDragAction>(GDK_ACTION_COPY | GDK_ACTION_LINK));
  gtk_drag_dest_add_uri_targets(widget);
  g_signal_connect(widget, "drag-motion", G_CALLBACK(on_motion), nullptr);
  g_signal_connect(widget, "drag-leave", G_CALLBACK(on_leave), nullptr);
  g_signal_connect(widget, "drag-data-received", G_CALLBACK(on_data), nullptr);
}
