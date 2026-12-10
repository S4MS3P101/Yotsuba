use adw::prelude::*;
use gtk4 as gtk;
use libadwaita as adw;

const SHORTCUTS_UI: &str = r#"
<interface>
  <object class="GtkShortcutsWindow" id="shortcuts">
    <property name="modal">true</property>
    <child>
      <object class="GtkShortcutsSection">
        <property name="section-name">shortcuts</property>
        <property name="visible">true</property>
        <child>
          <object class="GtkShortcutsGroup">
            <property name="title">Playback</property>
            <child>
              <object class="GtkShortcutsShortcut">
                <property name="title">Play or Pause Preview</property>
                <property name="accelerator">space k</property>
              </object>
            </child>
            <child>
              <object class="GtkShortcutsShortcut">
                <property name="title">Back 1 Frame</property>
                <property name="accelerator">Left comma</property>
              </object>
            </child>
            <child>
              <object class="GtkShortcutsShortcut">
                <property name="title">Forward 1 Frame</property>
                <property name="accelerator">Right period</property>
              </object>
            </child>
            <child>
              <object class="GtkShortcutsShortcut">
                <property name="title">Back 1 Second</property>
                <property name="accelerator">&lt;Shift&gt;Left j</property>
              </object>
            </child>
            <child>
              <object class="GtkShortcutsShortcut">
                <property name="title">Forward 1 Second</property>
                <property name="accelerator">&lt;Shift&gt;Right l</property>
              </object>
            </child>
          </object>
        </child>
        <child>
          <object class="GtkShortcutsGroup">
            <property name="title">Trimming</property>
            <child>
              <object class="GtkShortcutsShortcut">
                <property name="title">Set Trim Start Here</property>
                <property name="accelerator">i</property>
              </object>
            </child>
            <child>
              <object class="GtkShortcutsShortcut">
                <property name="title">Set Trim End Here</property>
                <property name="accelerator">o</property>
              </object>
            </child>
            <child>
              <object class="GtkShortcutsShortcut">
                <property name="title">Jump to Trim Start</property>
                <property name="accelerator">Home bracketleft</property>
              </object>
            </child>
            <child>
              <object class="GtkShortcutsShortcut">
                <property name="title">Jump to Trim End</property>
                <property name="accelerator">End bracketright</property>
              </object>
            </child>
            <child>
              <object class="GtkShortcutsShortcut">
                <property name="title">Reset Trim</property>
                <property name="accelerator">r</property>
              </object>
            </child>
          </object>
        </child>
        <child>
          <object class="GtkShortcutsGroup">
            <property name="title">Timeline</property>
            <child>
              <object class="GtkShortcutsShortcut">
                <property name="title">Zoom In Timeline (or Ctrl + Scroll)</property>
                <property name="accelerator">&lt;Control&gt;plus</property>
              </object>
            </child>
            <child>
              <object class="GtkShortcutsShortcut">
                <property name="title">Zoom Out Timeline (or Ctrl + Scroll)</property>
                <property name="accelerator">&lt;Control&gt;minus</property>
              </object>
            </child>
            <child>
              <object class="GtkShortcutsShortcut">
                <property name="title">Reset Timeline Zoom</property>
                <property name="accelerator">&lt;Control&gt;0 0</property>
              </object>
            </child>
          </object>
        </child>
        <child>
          <object class="GtkShortcutsGroup">
            <property name="title">Tools</property>
            <child>
              <object class="GtkShortcutsShortcut">
                <property name="title">Crop Video</property>
                <property name="accelerator">c</property>
              </object>
            </child>
            <child>
              <object class="GtkShortcutsShortcut">
                <property name="title">Audio and Video Properties</property>
                <property name="accelerator">m</property>
              </object>
            </child>
            <child>
              <object class="GtkShortcutsShortcut">
                <property name="title">Output Preview</property>
                <property name="accelerator">p</property>
              </object>
            </child>
            <child>
              <object class="GtkShortcutsShortcut">
                <property name="title">Keyboard Shortcuts</property>
                <property name="accelerator">&lt;Control&gt;question</property>
              </object>
            </child>
          </object>
        </child>
      </object>
    </child>
  </object>
</interface>
"#;

pub fn show_shortcuts_dialog(window: &adw::ApplicationWindow) {
    let builder = gtk::Builder::from_string(SHORTCUTS_UI);
    if let Some(win) = builder.object::<gtk::ShortcutsWindow>("shortcuts") {
        win.set_transient_for(Some(window));
        win.present();
        gtk::prelude::GtkWindowExt::set_focus(&win, gtk::Widget::NONE);
        gtk::prelude::GtkWindowExt::set_focus_visible(&win, false);
    }
}
