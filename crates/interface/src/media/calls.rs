use lince_boards::communication::{Intent, Media, MediaHost};
use lince_content::{reactive::RtExt, rows::NodeIdx, vocab::ItemId, world::World};
use lince_media_components::calls::{self, Panel};
use std::rc::Rc;
struct Host(Rc<Panel>);
impl Media for Host {
    fn mount(&self, w: &mut World, item: ItemId, window: Rc<lince_boards::communication::CallState>) {
        self.0.register(w,item,Some(Rc::new(move |w| window.selection(w,item))));
    }
    fn active(&self, w: &World) -> bool {
        w.peek(self.0.run).flatten().is_some()
    }
    fn start(&self, w: &mut World, owner: ItemId, thread: u64, person: u64, intent: Intent) {
        let intent = match intent {
            Intent::Audio => calls::Intent::Audio,
            Intent::Video => calls::Intent::Video,
            Intent::Screen => calls::Intent::Screen,
            Intent::Join => calls::Intent::Join,
            Intent::Group => return,
        };
        self.0.start(
            w,
            owner,
            Some(calls::Start {
                thread,
                person,
                intent,
                inputs: None,
            }),
        );
    }
    fn controls(&self, w: &mut World, root: NodeIdx) {
        let root = lince_controls::look::column(w, root, 4.);
        w.part_key(root, "geist-authority");
        self.0.show(w, root, false);
    }
}
pub fn install(w: &mut World) {
    let panel = Panel::new(w);
    w.set_ext(Rc::new(MediaHost(Rc::new(Host(panel)))));
}
pub fn declare(w: &mut World, item: ItemId, title: &str) {
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, root| {
            let root = lince_controls::look::frame(w, root, "Local media test");
            w.part_key(root, "geist-authority");
            lince_controls::look::block_input(w, root);
            let panel = Panel::new(w);
            panel.register(w,item,None);
            panel.preview(w, root, item);
            let run = panel.run;
            w.on_cleanup(move |w| {
                if let Some(id) = w.peek(run).flatten() {
                    w.forget_run(id);
                }
            });
        }),
    );
}
