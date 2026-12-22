use crate::device::CURRENT_DEVICE;
use crate::font::{Fonts, font_from_style, NORMAL_STYLE};
use crate::framebuffer::{Framebuffer, UpdateMode};
use crate::color::TEXT_NORMAL;
use crate::geom::{Rectangle};
use crate::view::{View, Event, Hub, Bus, Id, ID_FEEDER, RenderQueue, RenderData};
use crate::context::Context;

pub struct ResultsLabel {
    id: Id,
    rect: Rectangle,
    children: Vec<Box<dyn View>>,
    count: usize,
    // The search stopped at this many: there may be more.
    capped: bool,
    completed: bool,
}

impl ResultsLabel {
    pub fn new(rect: Rectangle, count: usize, capped: bool, completed: bool) -> ResultsLabel {
        ResultsLabel {
            id: ID_FEEDER.next(),
            rect,
            children: Vec::new(),
            count,
            capped,
            completed,
        }
    }

    pub fn update(&mut self, count: usize, capped: bool, rq: &mut RenderQueue) {
        self.count = count;
        self.capped = capped;
        rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
    }

    fn text(&self) -> String {
        let qualifier = if self.count != 1 {
            "results"
        } else {
            "result"
        };

        if self.count == 0 {
            format!("No {}", qualifier)
        } else if self.capped {
            format!("First {} {}", self.count, qualifier)
        } else {
            format!("{} {}", self.count, qualifier)
        }
    }
}


impl View for ResultsLabel {
    fn handle_event(&mut self, evt: &Event, _hub: &Hub, _bus: &mut Bus, rq: &mut RenderQueue, _context: &mut Context) -> bool {
        match *evt {
            Event::EndOfSearch(_) => {
                self.completed = true;
                rq.add(RenderData::new(self.id, self.rect, UpdateMode::Gui));
                false
            },
            _ => false,
        }
    }

    fn render(&self, fb: &mut dyn Framebuffer, _rect: Rectangle, fonts: &mut Fonts) {
        let dpi = CURRENT_DEVICE.dpi;
        let font = font_from_style(fonts, &NORMAL_STYLE, dpi);
        let padding = font.em() as i32 / 2;
        let max_width = self.rect.width().saturating_sub(2 * padding as u32) as i32;
        let plan = font.plan(&self.text(), Some(max_width), None);
        let dx = padding + (max_width - plan.width) / 2;
        let dy = (self.rect.height() as i32 - font.x_heights.0 as i32) / 2;
        let pt = pt!(self.rect.min.x + dx, self.rect.max.y - dy);
        fb.draw_rectangle(&self.rect, TEXT_NORMAL[0]);
        let color = if self.completed {
            TEXT_NORMAL[1]
        } else {
            TEXT_NORMAL[2]
        };
        font.render(fb, color, &plan, pt);
    }

    fn rect(&self) -> &Rectangle {
        &self.rect
    }

    fn rect_mut(&mut self) -> &mut Rectangle {
        &mut self.rect
    }

    fn children(&self) -> &Vec<Box<dyn View>> {
        &self.children
    }

    fn children_mut(&mut self) -> &mut Vec<Box<dyn View>> {
        &mut self.children
    }

    fn id(&self) -> Id {
        self.id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_says_when_the_search_stopped_short() {
        let rect = Rectangle::default();
        assert_eq!(ResultsLabel::new(rect, 0, false, true).text(), "No results");
        assert_eq!(ResultsLabel::new(rect, 1, false, true).text(), "1 result");
        assert_eq!(ResultsLabel::new(rect, 500, true, true).text(), "First 500 results");
    }
}
