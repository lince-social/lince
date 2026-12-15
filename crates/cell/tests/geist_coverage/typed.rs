//! Parameters do not have stand-alone owner methods. Exercise each in its
//! actual containing evaluator and check the value that reaches the slot.
use super::*;
use management::Receipts;
use nucleus::{DecimalValue,geist::{Domain,Draft,Expr,Frame,graph::Conversion}};

fn exact(n:i128)->Value {json!(DecimalValue::from_integer(n))}

fn slot(expression:&Expr, domain:&Domain) -> Result<Value,String> {
    let draft:Draft=serde_json::from_value(json!({"name":"Typed decision","budget_ms":1000,
        "reads":{},"runtime":"rule","actions":[{"call":{"owner":"private","member":"set",
            "version":1,"args":{"value":null}},"slots":{"/value":{"value":expression,"domain":domain}}}]}))
        .map_err(|e|e.to_string())?;
    draft.validate()?;
    let mut frame=Frame::new(Default::default(),json!({"input":7}),Default::default());
    let routed=frame.resolve(&draft)?;
    assert_eq!(routed.actions.len(),1);
    Ok(routed.actions[0].0.args["value"].clone())
}

fn record(out:&mut Receipts, family:&str,name:&str, observed: &Value,refusal:&str) {
    assert!(out.insert(format!("{family}/{name}"),json!({"kind":"typed parameter",
        "result":nucleus::json::sha256_hex(observed).unwrap(),"refusal":refusal})).is_none());
}

fn expressions(out:&mut Receipts) {
    use Expr::*;
    let num=|x:i64|Box::new(Literal(json!(x)));
    let yes=||Box::new(Literal(json!(true)));
    let no=||Box::new(Literal(json!(false)));
    for (expr,expected) in [
        (Literal(json!(3)),json!(3)),
        (Record([("x".into(),*num(4))].into()),json!({"x":4})),
        (Sequence(vec![*num(2),*num(4)]),json!([2,4])),
        (Read("/event/input".into()),json!(7)),
        (Exists("/event/input".into()),json!(true)),
        (If(yes(),num(5),num(3)),json!(5)),
        (Equal(num(2),num(2)),json!(true)),
        (Less(num(1),num(3)),json!(true)),
        (All(vec![*yes(),*no()]),json!(false)),
        (Any(vec![*no(),*yes()]),json!(true)),
        (Not(yes()),json!(false)),
        (Add(num(3),num(2)),json!(5.)),
        (Sub(num(3),num(2)),json!(1.)),
        (Mul(num(3),num(2)),json!(6.)),
        (Div(num(3),num(2)),json!(1.5)),
        (SumExact(num(3),num(2)),exact(5)),
        (DifferenceExact(num(3),num(2)),exact(1)),
        (Exact(num(3)),exact(3)),
        (ExactText(num(3)),json!("3")),
        (EqualExact(num(3),num(3)),json!(true)),
        (Round(Box::new(Literal(json!(-1.75)))),json!(-2)),
        (Clamp(num(3),0.,1.),json!(1.)),
        (Choose(num(1),vec![json!("red"),json!("blue")]),json!("blue")),
        (ToReal(yes()),json!(1.)),
    ] {
        let wire=json!(expr);
        let member=wire.as_object().unwrap().keys().next().unwrap();
        let selected=slot(&expr,&Domain::Choice(vec![expected.clone()])).unwrap();
        assert_eq!(selected,expected);
        let rejected=slot(&expr,&Domain::Choice(vec![json!("incompatible")])).unwrap_err();
        assert!(rejected.contains("Outside the delegated domain"));
        record(out,"expressions",member,&selected,"same expression outside the authorized slot domain");
    }
    let direct=out["expressions/read"].clone();
    record(out,"runtimes","rule",&direct,"disallowed slot value");
}

fn domains(out:&mut Receipts) {
    use Domain::*;
    let min=DecimalValue::from_integer(0);
    let max=DecimalValue::from_integer(10);
    let payload=json!({"owner":"desk","kind":"item","id":"a"});
    for (domain,good,bad) in [
        (Number{min:0.,max:3.,unit:"m".into()},json!(2.),json!(4.)),
        (Integer{min:-1,max:3},json!(-1),json!(1.5)),
        (Decimal{min,max},exact(3),exact(12)),
        (DecimalText{min,max},json!("3"),json!("003")),
        (Boolean,json!(false),json!(1)),
        (Nullable(Box::new(Boolean)),Value::Null,json!(1)),
        (Unsigned{min:0,max:8},json!(3),json!(-1)),
        (Real32{min:0.,max:4.},json!(1.25),json!(1.0e-60)),
        (Tensor{shape:vec![1,2],element:Box::new(Boolean)},json!([true,false]),json!([true])),
        (Variant([("ok".into(),Boolean)].into()),json!({"ok":true}),json!({"no":true})),
        (Reference{owner:"desk".into(),kind:"item".into()},payload,json!({"owner":"other","kind":"item","id":"a"})),
        (Text{bytes:3},json!("abc"),json!("abcd")),
        (Choice(vec![json!("yes")]),json!("yes"),json!("no")),
        (List{max:2,element:Box::new(Boolean)},json!([true]),json!([true,1])),
        (Object([("x".into(),Boolean)].into()),json!({"x":true}),json!({"x":true,"y":false})),
    ] {
        let wire=json!(domain);
        let member=wire.as_str().or_else(||wire.as_object()?.keys().next().map(String::as_str)).unwrap();
        let value=slot(&Expr::Literal(good.clone()),&domain).unwrap();
        assert_eq!(value,good);
        assert!(slot(&Expr::Literal(bad),&domain).unwrap_err().contains("Outside the delegated domain"));
        record(out,"domains",member,&value,"wrong shape, unit range or primitive in assigned slot");
    }
}

fn conversions(out:&mut Receipts) {
    use Conversion::*;
    for (conversion,input,expected,bad) in [
        (Identity,json!(2),json!(2),None),
        (ParseJson{path:"/x".into()},json!("{\"x\":1}"),json!(1),Some(json!("{}"))),
        (JsonText,json!([1,2]),json!("[1,2]"),None),
        (Decimal{numerator:3,denominator:2,scale:0,rounding:None},json!(2),exact(3),Some(json!("no"))),
        (Real{scale:2.,offset:3.},json!(5),json!(13.),Some(json!(false))),
        (Wrap{scale:1.,offset:0.,period:360.,lower:0.},json!(-1),json!(359.),Some(json!([]))),
        (Count,json!([3,4]),json!(2),Some(json!(0))),
        (Norm,json!([3,4]),json!(5.),Some(json!([]))),
        (Mean,json!([2,4]),json!(3.),Some(json!([false]))),
        (RootMeanSquare,json!([4]),json!(4.),Some(json!([]))),
        (Component{index:1},json!([8,9]),json!(9),Some(json!([8]))),
        (Flag,json!(true),json!(1),Some(json!(1))),
        (Vector{direction:[0.,1.,0.]},json!(3),json!([0.,3.,0.]),Some(json!([]))),
        (Rotate{rotation:[[0.,-1.,0.],[1.,0.,0.],[0.,0.,1.]],translation:[1.,2.,3.]},
            json!([2,3,4]),json!([-2.,4.,7.]),Some(json!([1,2]))),
        (Crossing{threshold:4.,rearm_below:2.},json!({"previous":3,"armed":true,"current":5}),
            json!({"previous":5.,"armed":false,"crossed":true}),Some(json!({"armed":1}))),
    ] {
        let wire=json!(conversion);
        let member=wire["kind"].as_str().unwrap();
        let result=conversion.apply(&input).unwrap();
        assert_eq!(result,expected,"{member}");
        let why=if let Some(invalid)=bad {
            assert!(conversion.apply(&invalid).is_err());
            "invalid input for named conversion"
        } else {
            // Identity and JSON encoding are total over JSON. Their
            // destination still has to accept the result.
            let value=Expr::Literal(result.clone());
            assert_eq!(slot(&value,&Domain::Choice(vec![expected])).unwrap(),result);
            assert!(slot(&value,&Domain::Boolean).is_err());
            "converted result incompatible with the destination"
        };
        record(out,"conversions",member,&result,why);
    }
}

pub(super) fn exercise() -> Receipts {
    let mut proof=Receipts::new();
    expressions(&mut proof);
    domains(&mut proof);
    conversions(&mut proof);
    proof
}
