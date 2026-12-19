// OCCT reference for the fixed bracket trial. No OCCT object crosses the ABI.
#include <BRepAdaptor_Surface.hxx>
#include <BRepAlgoAPI_BooleanOperation.hxx>
#include <BRepAlgoAPI_Cut.hxx>
#include <BRepAlgoAPI_Fuse.hxx>
#include <BRepAlgoAPI_Section.hxx>
#include <BRepBuilderAPI_MakeFace.hxx>
#include <BRepBuilderAPI_MakePolygon.hxx>
#include <BRepCheck_Analyzer.hxx>
#include <BRepFilletAPI_MakeFillet.hxx>
#include <BRepGProp.hxx>
#include <BRepOffsetAPI_MakeThickSolid.hxx>
#include <BRepOffsetAPI_ThruSections.hxx>
#include <BRepPrimAPI_MakeBox.hxx>
#include <BRepPrimAPI_MakeCylinder.hxx>
#include <BRepPrimAPI_MakePrism.hxx>
#include <GProp_GProps.hxx>
#include <HLRAlgo_Projector.hxx>
#include <HLRBRep_Algo.hxx>
#include <HLRBRep_HLRToShape.hxx>
#include <Precision.hxx>
#include <STEPControl_Reader.hxx>
#include <ShapeFix_Shape.hxx>
#include <Standard_Version.hxx>
#include <TopExp.hxx>
#include <TopExp_Explorer.hxx>
#include <TopTools_IndexedMapOfShape.hxx>
#include <TopTools_ListIteratorOfListOfShape.hxx>
#include <TopoDS.hxx>
#include <TopoDS_Wire.hxx>
#include <TopoDS_Face.hxx>
#include <gp_Ax2.hxx>
#include <gp_Pln.hxx>
#include <gp.hxx>
#include <Standard_Failure.hxx>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <sstream>
#include <stdexcept>

namespace {
struct Link { uint32_t from, to, kind; };
struct Answer {
    double volume, error;
    uint32_t bore, top, rim, count;
    Link links[256];
    char message[512];
    void link(uint32_t a, uint32_t b, uint32_t kind) {
        if (count >= 256) throw std::runtime_error("Too many face links");
        links[count++] = {a, b, kind};
    }
};
static_assert(sizeof(Answer) == 32 + 256 * 12 + 512);
struct Session {
    TopoDS_Wire wire;
    TopoDS_Shape block, bored, resized;
};
int report(Answer& a, int code, const char* message) {
    std::snprintf(a.message, sizeof(a.message), "%s", message ? message : "OCCT exception");
    return code;
}
TopoDS_Wire profile(double width, double depth, double z, double x = 0, double y = 0) {
    BRepBuilderAPI_MakePolygon p;
    p.Add(gp_Pnt(x, y, z));
    p.Add(gp_Pnt(x + width, y, z));
    p.Add(gp_Pnt(x + width, y + depth, z));
    p.Add(gp_Pnt(x, y + depth, z));
    p.Close();
    return p.Wire();
}
void valid(const TopoDS_Shape& s) {
    if (s.IsNull() || !BRepCheck_Analyzer(s).IsValid())
        throw std::runtime_error("Invalid or missing topology");
}
TopoDS_Face top_face(const TopoDS_Shape& s, double h) {
    for (TopExp_Explorer e(s, TopAbs_FACE); e.More(); e.Next()) {
        const auto& f = TopoDS::Face(e.Current());
        BRepAdaptor_Surface surface(f);
        if (surface.GetType() == GeomAbs_Plane &&
            std::abs(surface.Plane().Axis().Direction().Z()) > 0.999999 &&
            std::abs(surface.Plane().Location().Z() - h) < Precision::Confusion())
            return f;
    }
    throw std::runtime_error("No top cap");
}
// Use indexed topology from the same live shapes across both operations.
// The initial selection is geometric. Subsequent references follow OCCT
// operation history exclusively. New surfaces also include tool faces.
void history(BRepAlgoAPI_BooleanOperation& op, const TopoDS_Shape& input,
             uint32_t base, Answer& a, double h) {
    TopTools_IndexedMapOfShape before, after;
    TopExp::MapShapes(input, TopAbs_FACE, before);
    TopExp::MapShapes(op.Shape(), TopAbs_FACE, after);
    if (before.Extent() >= 1000 || after.Extent() >= 1000)
        throw std::runtime_error("Face count outside the bracket budget");
    bool inherited[1000] = {};
    const auto top = top_face(input, h);
    if (base == 1000) a.top = base + before.FindIndex(top);
    for (int i = 1; i <= before.Extent(); ++i) {
        const auto& f = before(i);
        const auto source = base + i;
        if (base == 1000 && BRepAdaptor_Surface(TopoDS::Face(f)).GetType() == GeomAbs_Cylinder)
            a.bore = source;
        const int kept = after.FindIndex(f);
        if (kept) {
            a.link(source, base + 1000 + kept, 0);
            inherited[kept] = true;
        }
        for (TopTools_ListIteratorOfListOfShape it(op.Modified(f)); it.More(); it.Next()) {
            const int k = after.FindIndex(it.Value());
            if (!k) continue;
            a.link(source, base + 1000 + k, 1);
            inherited[k] = true;
            // Offer the bored cap for explicit repair, without resolving the split.
            if (base == 2000 && top.IsSame(f)) {
                TopTools_IndexedMapOfShape wires;
                TopExp::MapShapes(it.Value(), TopAbs_WIRE, wires);
                if (wires.Extent() > 1) a.rim = base + 1000 + k;
            }
        }
        if (op.IsDeleted(f)) a.link(source, 0, 2);
    }
    for (int i = 1; i <= after.Extent(); ++i)
        if (!inherited[i]) a.link(0, base + 1000 + i, 3);
}
int evaluate(Session& s, uint32_t op, const double* p, const char* step, size_t len, Answer& a) {
    const double w = p[0], d = p[1], h = p[2], r = p[3] / 2;
    const gp_Ax2 axis(gp_Pnt(w/2, d/2, -1), gp::DZ());
    if (op == 1) {
        s.wire = profile(w, d, 0);
        valid(s.wire);
        return report(a, 0, "Closed, dimensioned rectangular wire");
    }
    if (op == 2) {
        valid(s.wire);
        s.block = BRepPrimAPI_MakePrism(BRepBuilderAPI_MakeFace(s.wire).Face(), gp_Vec(0, 0, h)).Shape();
        valid(s.block);
        return report(a, 0, "Prism from sketch face");
    }
    if (op == 7) {
        STEPControl_Reader reader;
        std::istringstream stream(std::string(step, len));
        if (reader.ReadStream("sealed.step", stream) != IFSelect_RetDone || !reader.TransferRoots())
            return report(a, 1, "No transferable STEP roots");
        ShapeFix_Shape fix(reader.OneShape());
        fix.SetPrecision(p[10]);
        fix.Perform();
        valid(fix.Shape());
        // The read-back solid's volume is what the STEP readback is qualified on.
        GProp_GProps props;
        const double relative = BRepGProp::VolumeProperties(fix.Shape(), props, 1.e-9, true);
        a.volume = props.Mass();
        if (relative < 0 || !std::isfinite(relative) || !std::isfinite(a.volume) || a.volume <= 0)
            return report(a, 2, "No usable closed volume or error estimate in the read-back STEP");
        a.error = relative * a.volume;
        std::snprintf(a.message, sizeof(a.message), "Transferred and checked healed shape, volume %.12g mm3", a.volume);
        return 0;
    }
    if (op == 3 || op == 10) {
        valid(s.block);
        const double radius = op == 3 ? r : p[8] / 2;
        BRepAlgoAPI_Cut cut(s.block, BRepPrimAPI_MakeCylinder(axis, radius, h+2).Shape());
        if (!cut.IsDone()) return report(a, 1, "Cut refused");
        valid(cut.Shape());
        GProp_GProps props;
        const double relative = BRepGProp::VolumeProperties(cut.Shape(), props, 1.e-9, true);
        a.volume = props.Mass();
        if (relative < 0 || !std::isfinite(relative) || !std::isfinite(a.volume) || a.volume <= 0)
            return report(a, 2, "No usable closed volume or error estimate");
        a.error = relative * a.volume;
        if (op == 3) {
            s.bored = cut.Shape();
            history(cut, s.block, 0, a, h);
        }
        std::snprintf(a.message, sizeof(a.message), "Bore diameter %.9g mm, volume %.12g mm3", 2*radius, a.volume);
        return 0;
    }
    valid(s.bored);
    switch (op) {
    case 4: {
        BRepFilletAPI_MakeFillet fillet(s.bored);
        TopExp_Explorer edge(s.bored, TopAbs_EDGE);
        if (!edge.More()) return report(a, 1, "No edge");
        fillet.Add(p[4], TopoDS::Edge(edge.Current()));
        fillet.Build();
        valid(fillet.Shape());
        return report(a, 0, "Rounded first boundary edge");
    }
    case 5: {
        TopTools_ListOfShape remove;
        remove.Append(top_face(s.bored, h));
        BRepOffsetAPI_MakeThickSolid shell;
        shell.MakeThickSolidByJoin(s.bored, remove, -p[5], p[10]);
        valid(shell.Shape());
        return report(a, 0, "Inward offset without top cap");
    }
    case 6: {
        BRepOffsetAPI_ThruSections loft(true, false, p[10]);
        loft.AddWire(s.wire);
        loft.AddWire(profile(w*p[6], d*p[6], h, (1-p[6])*w/2, (1-p[6])*d/2));
        loft.Build();
        valid(loft.Shape());
        BRepAlgoAPI_Cut bored(loft.Shape(), BRepPrimAPI_MakeCylinder(axis, r, h+2).Shape());
        valid(bored.Shape());
        return report(a, 0, "Two outer sections with a straight through-bore");
    }
    case 8: {
        BRepAlgoAPI_Section section(s.bored, gp_Pln(gp_Pnt(0, 0, p[7]), gp::DZ()));
        valid(section.Shape());
        if (!TopExp_Explorer(section.Shape(), TopAbs_EDGE).More()) return report(a, 1, "Empty section");
        return report(a, 0, "Horizontal section edges");
    }
    case 9: {
        Handle(HLRBRep_Algo) hlr = new HLRBRep_Algo();
        hlr->Add(s.bored);
        hlr->Projector(HLRAlgo_Projector(gp_Ax2(gp::Origin(), gp_Dir(1, 1, 1))));
        hlr->Update();
        hlr->Hide();
        HLRBRep_HLRToShape lines(hlr);
        if (lines.VCompound().IsNull() || lines.HCompound().IsNull())
            return report(a, 1, "Incomplete visible or hidden edges");
        return report(a, 0, "Isometric visible and hidden edges");
    }
    case 11: {
        // Grow symmetrically so the bore stays centered. Both tools belong
        // to one operation, with one history from the original faces.
        const double extra = (p[9]-w)/2;
        TopTools_ListOfShape args, tools;
        args.Append(s.bored);
        tools.Append(BRepPrimAPI_MakeBox(gp_Pnt(w,0,0), extra,d,h).Shape());
        tools.Append(BRepPrimAPI_MakeBox(gp_Pnt(-extra,0,0), extra,d,h).Shape());
        BRepAlgoAPI_Fuse wider;
        wider.SetArguments(args);
        wider.SetTools(tools);
        wider.Build();
        if (!wider.IsDone()) return report(a, 1, "Resize refused");
        wider.SimplifyResult();
        valid(wider.Shape());
        s.resized = wider.Shape();
        history(wider, s.bored, 1000, a, h);
        return report(a, 0, "Extended both ends and unified coplanar faces");
    }
    case 12: {
        valid(s.resized);
        auto groove = BRepPrimAPI_MakeBox(gp_Pnt(w/2+p[9]/4-0.5,-1,h-1), 1,d+2,2).Shape();
        BRepAlgoAPI_Cut split(s.resized, groove);
        valid(split.Shape());
        history(split, s.resized, 2000, a, h);
        return report(a, 0, "Cut a transverse groove across the widened cap");
    }
    default: return report(a, 2, "Unknown operation");
    }
}
} // namespace

extern "C" const char* occt_version() noexcept { return OCC_VERSION_COMPLETE; }
extern "C" double occt_precision() noexcept { return Precision::Confusion(); }
extern "C" void* occt_session() noexcept {
    try { return new Session(); } catch (...) { return nullptr; }
}
extern "C" void occt_release(void* session) noexcept { delete static_cast<Session*>(session); }
extern "C" int occt_evaluate(void* session, uint32_t op, const double* dims,
                             const char* step, size_t len, Answer* answer) noexcept {
    try {
        return evaluate(*static_cast<Session*>(session), op, dims, step, len, *answer);
    } catch (const Standard_Failure& ex) {
        return report(*answer, op == 10 ? 1 : 2, ex.GetMessageString());
    } catch (const std::exception& ex) {
        return report(*answer, 2, ex.what());
    } catch (...) {
        return report(*answer, 2, "Unknown kernel exception");
    }
}
