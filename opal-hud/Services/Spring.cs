namespace Opal.Services;

/// <summary>
/// Critically/subtly under-damped spring integrator (60 FPS) producing authentic
/// Apple Liquid Glass Dynamic Island organic morphing with a crisp micro-settle.
/// </summary>
public struct SpringValue
{
    public double Value;
    public double Velocity;
    public double Target;

    public SpringValue(double initial)
    {
        Value = initial;
        Target = initial;
        Velocity = 0;
    }

    public void Snap(double v)
    {
        Value = v;
        Target = v;
        Velocity = 0;
    }

    public double Step(double dt, double stiffness = 290.0, double damping = 26.0)
    {
        dt = Math.Clamp(dt, 0.001, 0.033);
        double force = (Target - Value) * stiffness;
        double accel = force - Velocity * damping;
        Velocity += accel * dt;
        Value += Velocity * dt;

        if (Math.Abs(Target - Value) < 0.08 && Math.Abs(Velocity) < 0.5)
        {
            Value = Target;
            Velocity = 0;
        }
        return Value;
    }
}
