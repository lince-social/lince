use super::*;
use lince_laboratory::geist::{Digest,learning::feedback::*};
use std::collections::BTreeMap;

#[derive(Clone)]
struct Review {
    question:String,
    unit:String,
    study:Study,
    clips:BTreeMap<Digest,Vec<(u64,f64)>>,
    shown:Option<Presentation>,
}
impl Review {
    fn open(reply:&Value,question:String,first:String,second:String)->Result<Self,String>{
        let value=reply["result"]["Campaign"].as_object().ok_or("Run Compare alternatives first")?;
        // Do not duplicate the frozen weights in the presentation.
        let mut summary=serde_json::Map::new();
        for (name,v) in value {
            if name!="package" && name!="withheld" {summary.insert(name.clone(),v.clone());}
        }
        let report:campaign::Report=serde_json::from_value(Value::Object(summary))
            .map_err(|e|e.to_string())?;
        let mut names=report.reservation.order.iter();
        let a=if first.is_empty(){names.next().ok_or("Choose two methods")?}else{&first};
        let b=if second.is_empty(){names.find(|id|*id!=a).ok_or("Choose two methods")?}else{&second};
        let study=report.ballot(a,b,&question)?;
        let shown=study.clone().run(||false)?.next;
        let clips=[a,b].into_iter().flat_map(|id|&report.validation[id].trials)
            .map(|sample|(sample.trajectory,sample.clip.clone())).collect();
        Ok(Self{unit:report.score_unit,question,study,clips,shown})
    }

    fn vote(&self,preference:Preference)->Result<Self,String> {
        let pair=self.study.next.ok_or("All comparisons are complete")?;
        let viewed=self.shown.ok_or("Open the pair before recording a preference")?;
        let mut new=self.clone();
        new.study.votes.push(Vote{pair,viewed,judge:Judge::Human,preference});
        let i=pair.first+1;
        let n=usize::from(new.study.budget);
        new.study.next=(i<n).then_some(Match{first:i,second:n+i,evaluation_only:i+1==n && n>1});
        new.shown=new.study.clone().run(||false)?.next;
        Ok(new)
    }
}

pub(super) fn controls(w:&mut World,p:NodeIdx,e:Editor){
    let question=input(w,p,"What should the motion look like?","Which movement looks smoother?");
    let first=input(w,p,"First method, blank for automatic","");
    let second=input(w,p,"Second method, blank for automatic","");
    let state=w.signal(None::<Arc<Review>>);
    look::button(w,p,"Use the last experiment",move|w|{
        let open=||{
            let data=w.peek(e.reply).ok_or("Run Compare alternatives first")?;
            Review::open(&data,look::field_text(w,question).to_string(),
                look::field_text(w,first).trim().to_owned(),look::field_text(w,second).trim().to_owned())
        };
        match open(){
            Ok(r)=>w.set_always(state,Some(Arc::new(r))),
            Err(why)=>e.say(w,why),
        }
    });
    let body=look::column(w,p,4.);
    w.effect(move|w|{
        let Some(r)=w.get(state) else{return};
        let Some(v)=r.shown else {
            look::paragraph(w,body,look::BODY,look::INK,"Comparison complete. Show the ranking to inspect hard failures and held-out choices.");
            return;
        };
        let clips=v.clips.map(|key|&r.clips[&key]);
        let span=clips.iter().flat_map(|c|c.iter()).map(|(_,value)|value.abs())
            .fold(f64::EPSILON,f64::max);
        look::paragraph(w,body,look::BODY,look::INK,&format!("{}  ·  {} / {}",r.question,v.request,r.study.budget));
        look::paragraph(w,body,look::SMALL,look::MUTED,&format!(
            "Matched starts over {:.2} s, scale −{span:.3} to +{span:.3} {}. Last pair reserved for human evaluation when available.",
            v.duration_ns as f64*1e-9,r.unit));
        let row=look::wrap_row(w,body);
        for (label,clip) in ["Left","Right"].into_iter().zip(clips){
            let col=look::column(w,row,3.);
            look::label(w,col,look::SMALL,look::MUTED,label);
            let plot:String=clip.iter().map(|(_,x)|{
                let i=((x/span+1.)*3.5).round().clamp(0.,7.) as usize;
                ['▁','▂','▃','▄','▅','▆','▇','█'][i]
            }).collect();
            look::label(w,col,look::BODY,look::INK,&plot);
            for (t,x) in clip.iter().step_by(clip.len().div_ceil(6)) {
                look::label(w,col,look::SMALL,look::MUTED,&format!("{:.3} s  {x:+.4}",*t as f64*1e-9));
            }
        }
    });
    let row=look::wrap_row(w,p);
    use Preference::*;
    for (caption,vote) in [("Left",Left),("Right",Right),("Tie",Tie),("Neither",Neither),("Unsure",Unsure)] {
        look::button(w,row,caption,move|w|{
            let Some(review)=w.peek(state).flatten() else {e.say(w,"Show two runs first");return;};
            match review.vote(vote){
                Ok(next)=>w.set_always(state,Some(Arc::new(next))),
                Err(why)=>e.say(w,why),
            }
        });
    }
    e.command(w,p,"Show ranking and ignored choices",move|w|{
        let review=w.peek(state).flatten().ok_or("Open a comparison first")?;
        if review.shown.is_some(){return Err("Finish the anonymous comparisons first".into());}
        Ok(json!({"do":"model","task":{"Preferences":review.study}}))
    });
}
