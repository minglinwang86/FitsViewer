//! Read original headers independently from the displayed HDU.
//! 原始头按 HDU 单独读取，不把 primary 元数据合并进科学图像头。
use crate::{FitsApp,i18n::t};
use eframe::egui;
use serde_json::{json,Value};
#[derive(Default)]pub(super) struct Headers{selected:Option<usize>,pending:bool,text:Option<String>,error:String,filter:String}
impl Headers{
    pub fn select(&mut self,hdu:usize){self.selected=Some(hdu);self.text=None;self.error.clear();self.pending=false;}
    pub fn accept(&mut self,hdu:usize,result:Result<Value,String>){if self.selected!=Some(hdu){return;}self.pending=false;match result{Ok(value)=>{if value["hdu"].as_u64()==Some(hdu as u64){self.text=value["header"].as_str().map(str::to_owned);self.error.clear();}},Err(error)=>self.error=error}}
}
impl FitsApp{
    pub(super) fn header_ui(&mut self,ui:&mut egui::Ui,ctx:&egui::Context){
        let Some(image)=&self.image else{return;};let current=image.info.hdu;
        let selected=self.header.selected.get_or_insert(current);let previous=*selected;
        ui.horizontal(|ui|{
            egui::ComboBox::from_id_salt("original-header-hdu").selected_text(format!("HDU {}",*selected)).show_ui(ui,|ui|{for hdu in &image.info.hdus{ui.selectable_value(selected,hdu.index,format!("{} · {}",hdu.index,hdu.name));}});
            if ui.button(t("Copy JSON")).clicked(){ctx.copy_text(json!({"path":image.info.path,"hdu":*selected,"header":if *selected==current{Some(image.info.header.as_str())}else{self.header.text.as_deref()}}).to_string());}
        });
        if previous!=*selected{self.header.text=None;self.header.error.clear();self.header.pending=false;}
        if *selected!=current && self.header.text.is_none() && !self.header.pending && self.header.error.is_empty(){self.header.pending=true;self.science.request_labeled(ctx,self.generation,"header",&format!("header.{}",*selected),json!({"path":image.info.path,"hdu":*selected}));}
        if self.header.pending{ui.spinner();}if !self.header.error.is_empty(){ui.label(&self.header.error);}
        let text=if *selected==current{image.info.header.as_str()}else{self.header.text.as_deref().unwrap_or("")};
        // Filtering only changes what is displayed; Copy JSON still exports the complete raw header.
        // 过滤仅影响显示；复制仍导出完整原始文件头，不修改原始内容。
        let filter=&mut self.header.filter;
        ui.horizontal(|ui|{
            let clear_size=ui.spacing().interact_size.y;
            ui.add(egui::TextEdit::singleline(filter).hint_text(t("Filter keywords")).desired_width(180.));
            if !filter.is_empty() && crate::icons::ghost_icon_button(ui,crate::icons::Icon::Close,t("Clear filter"),clear_size,None).clicked(){filter.clear();}
        });
        let needle=filter.trim().to_lowercase();
        if needle.is_empty(){
            egui::ScrollArea::both().id_salt("original-header-text").show(ui,|ui|{ui.monospace(text);});
        }else{
            let cards=header_cards(text);
            let shown:Vec<&str>=cards.iter().copied().filter(|card|card.to_lowercase().contains(&needle)).collect();
            ui.weak(format!("{} / {}",shown.len(),cards.len()));
            egui::ScrollArea::both().id_salt("original-header-text").show(ui,|ui|{ui.monospace(shown.join("\n"));});
        }
    }
}

/// Split a header into display cards: newline-separated text, or raw 80-column FITS cards.
/// 文件头按行拆分；若为无换行的原始 FITS 头则按 80 列卡片拆分。
fn header_cards(text:&str)->Vec<&str>{
    if text.contains('\n') || !text.is_ascii(){return text.lines().collect();}
    (0..text.len()).step_by(80).map(|start|&text[start..(start+80).min(text.len())]).filter(|card|!card.trim().is_empty()).collect()
}

#[cfg(test)]
mod tests{
    use super::header_cards;
    #[test]
    fn header_cards_split_lines_and_raw_eighty_column_blocks(){
        assert_eq!(header_cards("A = 1\nB = 2").len(),2);
        let raw=format!("{:<80}{:<80}{:<80}","SIMPLE  = T","BUNIT   = 'adu'","");
        assert_eq!(header_cards(&raw).len(),2);
    }
}
